//! Renaming a symbol everywhere it appears.
//!
//! The new name is asked for in a small floating prompt rather than on the status line: a
//! rename is a commitment across files, and it deserves to look like one. The prompt starts
//! holding the current name, so the common case is a small edit rather than retyping.
//!
//! The answer is a [`WorkspaceEdit`](crate::workspace::WorkspaceEdit), which is the part that
//! reaches files nothing has open.

use keydo_core::action::KeydoAction;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::BufferId;
use keydo_core::chars::char_is_word;
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::input::TextInputConfig;
use keydo_core::input::TextInputMapper;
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
use ropey::RopeSlice;

use crate::apply::ResolvedEdit;
use crate::position::Position;

/// How wide the prompt is, and how far in from the edges it will let itself be squeezed.
const WIDTH: u16 = 48;
/// A border, the input, and the bottom border.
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

/// What the prompt needs to remember to ask the question once the name is typed.
pub(crate) struct RenamePrompt {
    input: InputLine,
    buffer_id: BufferId,
    uri: String,
    /// Where the cursor was when the rename was asked for, in the server's coordinates.
    position: Position,
    /// The name the symbol has now, so an unchanged answer can be dropped rather than sent.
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
        ctx.window().remove_widget(widget_id);
        // A name that did not change is a rename that would touch every reference to write
        // back what is already there, which is a worse outcome than doing nothing.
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
        ctx.window().remove_widget(widget_id);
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

/// Opens the prompt. The request is not sent yet — there is nothing to send until a name is
/// typed, and `prepareRename` is not asked for: the server will refuse the rename itself if
/// the cursor is not on something renameable, and that refusal is the same answer.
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

/// The word the cursor is inside, which seeds the prompt.
///
/// Deliberately not asked of the server: `prepareRename` is a round trip for something the
/// buffer already knows, and a prompt that appears a beat after the key was pressed feels
/// broken even when it is correct.
pub(crate) fn word_at(text: RopeSlice, char_idx: usize) -> String {
    let len = text.len_chars();
    if len == 0 {
        return String::new();
    }
    // A cursor at the very end of a buffer sits past its last character, so look at that
    // character instead of at nothing.
    let at = char_idx.min(len.saturating_sub(1));
    if !char_is_word(text.char(at)) {
        return String::new();
    }
    let mut start = at;
    while start > 0 && char_is_word(text.char(start - 1)) {
        start -= 1;
    }
    let mut end = at + 1;
    while end < len && char_is_word(text.char(end)) {
        end += 1;
    }
    text.slice(start..end).to_string()
}

/// Puts the prompt in the window, centred, and gives it the focus.
///
/// Adding it is not enough: an unfocused prompt draws, takes no keys, and leaves the editor in
/// normal mode underneath it, which looks like the editor has stopped responding.
pub(crate) fn open(
    ctx: &mut dyn ExecutionContext,
    buffer_id: BufferId,
    uri: String,
    position: Position,
    current: String,
) -> anyhow::Result<()> {
    let prompt = RenamePrompt::new(buffer_id, uri, position, current);
    let handle = ctx.window().add_floating_focus::<RenameMode>(prompt, 250);
    ctx.window().set_focus(handle)?;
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

#[cfg(test)]
mod tests {
    use ropey::Rope;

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

    /// A window narrower than the prompt still has to contain it.
    #[test]
    fn a_narrow_window_shrinks_the_prompt_rather_than_overflowing() {
        let cramped = Rect { x: 0, y: 0, width: 20, height: 2 };

        let area = centered(cramped);

        assert!(area.x + area.width <= cramped.width);
        assert!(area.y + area.height <= cramped.height);
    }

    #[test]
    fn the_word_under_the_cursor_seeds_the_prompt() {
        let rope = Rope::from_str("let total_count = 1;\n");
        let text = rope.slice(..);

        assert_eq!(word_at(text, 4), "total_count", "at its start");
        assert_eq!(word_at(text, 9), "total_count", "in the middle");
        assert_eq!(word_at(text, 14), "total_count", "on its last character");
    }

    #[test]
    fn a_cursor_on_punctuation_seeds_nothing() {
        let rope = Rope::from_str("a + b\n");
        assert_eq!(word_at(rope.slice(..), 2), "");
    }

    #[test]
    fn an_empty_buffer_seeds_nothing() {
        let rope = Rope::from_str("");
        assert_eq!(word_at(rope.slice(..), 0), "");
    }

    /// A cursor past the end of the text names the end, and the word there is the last one.
    #[test]
    fn a_cursor_past_the_end_still_finds_the_last_word() {
        let rope = Rope::from_str("value");
        assert_eq!(word_at(rope.slice(..), 99), "value");
    }
}
