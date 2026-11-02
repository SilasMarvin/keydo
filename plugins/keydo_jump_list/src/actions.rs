//! Going back and forth over the jump list, and saving a selection to it.

use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::deps::anyhow;
use keydo_core::plugin::deps::anyhow::Context as _;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::document::ViewAlign;
use keydo_core::tui::widget::editor::Editor;

use crate::Location;

pub struct JumpBackward;

impl KeydoAction for JumpBackward {
    const ID: &'static str = "keydo_jump_list.jump_backward";
    const TITLE: &'static str = "Jump Backward";
    const DESCRIPTION: &'static str = "Go back <count> places in the window's jump list.";
    const CATEGORY: &'static str = "Jump List";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(JumpBackward, *, jump_backward);

fn jump_backward(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    let count = count(ctx);
    if let Some(to) = crate::backward(ctx, Location::of(editor), count) {
        go(editor, ctx, to)?;
    }
    Ok(WidgetActionOutcome::Done)
}

pub struct JumpForward;

impl KeydoAction for JumpForward {
    const ID: &'static str = "keydo_jump_list.jump_forward";
    const TITLE: &'static str = "Jump Forward";
    const DESCRIPTION: &'static str = "Go forward <count> places in the window's jump list.";
    const CATEGORY: &'static str = "Jump List";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(JumpForward, *, jump_forward);

fn jump_forward(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    let count = count(ctx);
    if let Some(to) = crate::forward(ctx, count) {
        go(editor, ctx, to)?;
    }
    Ok(WidgetActionOutcome::Done)
}

pub struct SaveSelection;

impl KeydoAction for SaveSelection {
    const ID: &'static str = "keydo_jump_list.save_selection";
    const TITLE: &'static str = "Save Selection";
    const DESCRIPTION: &'static str = "Push the selection onto the window's jump list.";
    const CATEGORY: &'static str = "Jump List";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(SaveSelection, *, save_selection);

fn save_selection(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    crate::push(ctx, Location::of(editor));
    Ok(WidgetActionOutcome::Done)
}

/// Moves within the editor's own buffer; shows another buffer otherwise.
fn go(editor: &mut Editor, ctx: &mut dyn ExecutionContext, to: Location) -> anyhow::Result<()> {
    if editor.document.buffer.read().id == to.buffer {
        editor.set_selection(to.selection);
        editor.align_view(ViewAlign::Center);
        return Ok(());
    }
    let handle = ctx
        .buffers()
        .lease(to.buffer)
        .with_context(|| format!("Buffer {} is not open", to.buffer))?;
    let mut window = ctx.current_window().context("No window to jump in")?;
    window.set_active_buffer_with_selection(handle, to.selection);
    Ok(())
}

/// The keybind's count prefix, defaulting to 1.
fn count(ctx: &mut dyn ExecutionContext) -> usize {
    ctx.current_window()
        .and_then(|window| window.pending_keys().count)
        .map_or(1, |count| count.get())
}
