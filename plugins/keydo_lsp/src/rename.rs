//! Renaming a symbol everywhere it appears.
//!
//! The new name is typed into a floating prompt; the answer is a workspace edit.

use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::BufferId;
use keydo_core::chars;
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::input::TextInputConfig;
use keydo_core::input::TextInputMapper;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::anyhow;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::BorderType;
use keydo_core::plugin::deps::ratatui::widgets::Borders;
use keydo_core::register_mode;
use keydo_core::register_widget_action_in;
use keydo_core::term::InputResult;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::CurrentWidgetContext;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::ViewContext;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::cursor::Cursor;
use keydo_core::tui::widget::input_line::InputLine;
use serde_json::json;

use crate::LspPlugin;
use crate::apply::Origin;
use crate::apply::ResolvedEdit;
use crate::servers::RequestFailed;
use crate::wire::capabilities::Feature;
use crate::wire::position::Position;
use crate::wire::workspace;

const WIDTH: u16 = 48;
/// A border, the input line, and a border.
const HEIGHT: u16 = 3;

pub(crate) struct RenameMode;

register_mode! {
    RenameMode {
        const ID: &'static str = "keydo_lsp.rename";
        const TITLE: &'static str = "Rename";
        const DESCRIPTION: &'static str = "Type the new name for the symbol under the cursor.";
        type Widget = RenamePrompt;
    }
}

/// The prompt, holding what asking the server will need once a name is typed.
pub(crate) struct RenamePrompt {
    input: InputLine,
    buffer_id: BufferId,
    uri: String,
    /// Where the cursor was when the rename was asked for, in the server's coordinates.
    position: Position,
    /// The name the symbol has now.
    current: String,
}

impl RenamePrompt {
    fn new(buffer_id: BufferId, uri: String, position: Position, current: String) -> Self {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(" Rename to ");
        let mut input =
            InputLine::new().with_block(block).with_mapper(TextInputMapper::new(TextInputConfig {
                allow_tab: false,
                allow_enter: false,
                ..Default::default()
            }));
        input.set_text(&current);
        Self { input, buffer_id, uri, position, current }
    }

    fn commit(
        &mut self,
        widget_id: WidgetId,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> WidgetActionResult<Self> {
        let new_name = self.input.text();
        if let Some(mut window) = ctx.current_window() {
            window.remove_widget(widget_id);
        }
        if new_name.is_empty() || new_name == self.current {
            return Ok(WidgetActionOutcome::Done);
        }
        ctx.dispatch().dispatch_event::<RenameRequested>(RenameRequest {
            buffer_id: self.buffer_id,
            uri: self.uri.clone(),
            position: self.position,
            new_name,
        });
        Ok(WidgetActionOutcome::Done)
    }

    fn cancel(
        &mut self,
        widget_id: WidgetId,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> WidgetActionResult<Self> {
        if let Some(mut window) = ctx.current_window() {
            window.remove_widget(widget_id);
        }
        Ok(WidgetActionOutcome::Done)
    }
}

impl Renderable for RenamePrompt {
    fn render(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        ctx: &ViewContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
        let style = ctx.runtime().theme().get("ui.text");
        let text = self.input.text();
        self.input.render_with(area, buf, ctx, |_| Line::from(Span::styled(text, style)));
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Focusable for RenamePrompt {
    fn cursor(&self, area: Rect, ctx: &ViewContext) -> Option<Cursor> {
        self.input.cursor(area, ctx)
    }

    fn handle_input(
        &mut self,
        input: &TerminalInput,
        ctx: &mut dyn ExecutionContext,
    ) -> InputResult {
        self.input.handle_input(input, ctx)
    }
}

impl Floatable for RenamePrompt {
    fn floating_area(&self, full: Rect) -> Rect {
        centered(full)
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

/// The user typed a new name and pressed enter.
pub(crate) struct RenameRequested;

impl KeydoEvent for RenameRequested {
    type Scope = keydo_core::event::Global;
    type Payload = RenameRequest;
}

pub(crate) struct RenameRequest {
    pub(crate) buffer_id: BufferId,
    pub(crate) uri: String,
    pub(crate) position: Position,
    pub(crate) new_name: String,
}

/// A server answered a rename request.
pub(crate) struct RenameResolved;

impl KeydoEvent for RenameResolved {
    type Scope = keydo_core::event::Global;
    type Payload = ResolvedEdit;
}

/// Opens the prompt. Nothing is sent until a name is typed.
pub struct Rename;

impl KeydoAction for Rename {
    const ID: &'static str = "keydo_lsp.rename";
    const TITLE: &'static str = "Rename Symbol";
    const DESCRIPTION: &'static str = "Rename the symbol under the cursor, everywhere it is used.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

keydo_core::register_action!(Rename, crate::LspPlugin::rename);

/// Puts the prompt in the window, centred, and gives it the focus.
pub(crate) fn open(
    ctx: &mut dyn ExecutionContext,
    buffer_id: BufferId,
    uri: String,
    position: Position,
    current: String,
) -> anyhow::Result<()> {
    let prompt = RenamePrompt::new(buffer_id, uri, position, current);
    let Some(mut window) = ctx.current_window() else { return Ok(()) };
    let handle = window.add_floating_focus::<RenameMode>(prompt, 250);
    window.set_focus(handle)?;
    Ok(())
}

pub(crate) struct CommitRename;

impl KeydoAction for CommitRename {
    const ID: &'static str = "keydo_lsp.commit_rename";
    const TITLE: &'static str = "Commit Rename";
    const DESCRIPTION: &'static str = "Send the typed name to the language server.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<RenamePrompt>;
}

register_widget_action_in!(CommitRename, RenameMode, RenamePrompt::commit);

pub(crate) struct CancelRename;

impl KeydoAction for CancelRename {
    const ID: &'static str = "keydo_lsp.cancel_rename";
    const TITLE: &'static str = "Cancel Rename";
    const DESCRIPTION: &'static str = "Close the rename prompt without renaming anything.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<RenamePrompt>;
}

register_widget_action_in!(CancelRename, RenameMode, RenamePrompt::cancel);

impl LspPlugin {
    /// Opens the rename prompt over the symbol under the cursor.
    pub(crate) fn rename(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(buffer_id) = ctx.current_window().and_then(|window| window.active_buffer_id())
        else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(at) = self.selected(buffer_id, ctx) else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let uri = tracked.uri.clone();
        if !tracked.servers.iter().any(|attached| self.offers(attached, Feature::Rename)) {
            return Err(anyhow::anyhow!(
                "No language server here offers {}",
                Feature::Rename.label()
            ));
        }

        let current = match ctx.buffers().get(buffer_id) {
            Some(buffer_arc) => {
                let buffer = buffer_arc.read();
                let text = buffer.rope.slice(..);
                text.slice(chars::word_at(text, at.offset)).to_string()
            }
            None => String::new(),
        };

        open(ctx, buffer_id, uri, at.position, current)?;
        Ok(PluginActionOutcome::Done)
    }

    /// Asks one server to work out the rename.
    pub(crate) fn on_rename_requested(
        &mut self,
        request: &RenameRequest,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let Some(buffer_arc) = ctx.buffers().get(request.buffer_id) else {
            return Ok(());
        };
        let origin = Origin {
            buffer_id: request.buffer_id,
            epoch: buffer_arc.read().history.mutation_epoch(),
        };
        let Some(tracked) = self.tracked.get(&request.buffer_id) else {
            return Ok(());
        };
        let Some(attached) =
            tracked.servers.iter().find(|attached| self.offers(attached, Feature::Rename)).cloned()
        else {
            return Ok(());
        };
        let dispatch = ctx.dispatch().clone();
        let params = json!({
            "textDocument": { "uri": request.uri },
            "position": { "line": request.position.line, "character": request.position.character },
            "newName": request.new_name,
        });
        let server_name = attached.name.clone();
        let id = self.servers.next_request_id();
        self.servers.request(
            &attached,
            id,
            "textDocument/rename",
            params,
            Box::new(move |answer| match answer {
                Ok(result) => match workspace::WorkspaceEdit::from_wire(&result) {
                    Ok(edit) if edit.is_empty() => {
                        dispatch.dispatch_event::<UserNotification>(Notification::error(
                            "Nothing to rename here",
                        ));
                    }
                    Ok(edit) => {
                        dispatch.dispatch_event::<RenameResolved>(ResolvedEdit { edit, origin });
                    }
                    Err(refused) => {
                        dispatch.dispatch_event::<UserNotification>(Notification::error(
                            refused.to_string(),
                        ));
                    }
                },
                Err(RequestFailed::Cancelled) => {}
                Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
            }),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn the_prompt_sits_in_the_middle_of_the_window() {
        let full = Rect { x: 0, y: 0, width: 120, height: 40 };

        let area = centered(full);

        assert_eq!(area.width, WIDTH);
        assert_eq!(area.height, HEIGHT);
        // Balanced margins, to within the cell an odd remainder cannot split.
        assert_eq!(area.x, full.width - (area.x + area.width), "centred across");
        assert!(
            (area.y as i32 - (full.height - (area.y + area.height)) as i32).abs() <= 1,
            "centred down: {} above, {} below",
            area.y,
            full.height - (area.y + area.height)
        );
    }

    #[test]
    fn a_narrow_window_shrinks_the_prompt_rather_than_overflowing() {
        let cramped = Rect { x: 0, y: 0, width: 20, height: 2 };

        let area = centered(cramped);

        assert!(area.x + area.width <= cramped.width);
        assert!(area.y + area.height <= cramped.height);
    }
}
