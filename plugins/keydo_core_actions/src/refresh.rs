use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::register_action;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::document;
use keydo_core::tui::widget::editor::Editor;

use crate::CoreActionsPlugin;

pub struct RefreshBuffer;

impl KeydoAction for RefreshBuffer {
    const ID: &'static str = "keydo_core_actions.refresh_buffer";
    const TITLE: &'static str = "Refresh Buffer";
    const DESCRIPTION: &'static str =
        "Reload the currently focused editor buffer from disk, discarding local edits.";
    const CATEGORY: &'static str = "Core";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(RefreshBuffer, *, refresh_buffer);

pub struct RefreshAll;

impl KeydoAction for RefreshAll {
    const ID: &'static str = "keydo_core_actions.refresh_all";
    const TITLE: &'static str = "Refresh All";
    const DESCRIPTION: &'static str =
        "Reload every open file-backed buffer from disk, discarding local edits.";
    const CATEGORY: &'static str = "Core";
    type Params = ();
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(RefreshAll, refresh_all);

fn refresh_buffer(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut InputContext<'_>,
) -> WidgetActionResult<Editor> {
    document::refresh::refresh_buffer(&editor.document.buffer, ctx.runtime(), ctx.dispatch());
    Ok(WidgetActionOutcome::Done)
}

fn refresh_all(_payload: &(), ctx: &mut PluginExecutionContext) -> PluginActionResult {
    let dispatch = ctx.dispatch();
    let runtime = ctx.runtime();
    for buffer in ctx.buffers().values() {
        document::refresh::refresh_buffer(&buffer, runtime, dispatch);
    }
    Ok(PluginActionOutcome::Done)
}
