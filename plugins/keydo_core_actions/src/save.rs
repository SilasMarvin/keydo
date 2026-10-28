use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::register_action;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::document::save;
use keydo_core::tui::widget::editor::Editor;

use crate::CoreActionsPlugin;

pub struct SaveBuffer;

impl KeydoAction for SaveBuffer {
    const ID: &'static str = "keydo_core_actions.save_buffer";
    const TITLE: &'static str = "Save Buffer";
    const DESCRIPTION: &'static str = "Save the currently focused editor buffer.";
    const CATEGORY: &'static str = "Core";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(SaveBuffer, *, save_buffer);

pub struct SaveAll;

impl KeydoAction for SaveAll {
    const ID: &'static str = "keydo_core_actions.save_all";
    const TITLE: &'static str = "Save All";
    const DESCRIPTION: &'static str = "Save every open file with unsaved changes.";
    const CATEGORY: &'static str = "Core";
    type Params = ();
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(SaveAll, save_all);

fn save_buffer(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn keydo_core::context::ExecutionContext,
) -> WidgetActionResult<Editor> {
    editor.document.save_buffer(ctx.dispatch().clone());
    Ok(WidgetActionOutcome::Done)
}

fn save_all(
    _payload: &(),
    ctx: &mut dyn keydo_core::context::ExecutionContext,
) -> PluginActionResult {
    let dispatch = ctx.dispatch().clone();
    let buffers = ctx.buffers().values();
    for buffer in buffers {
        let unsaved = {
            let guard = buffer.read();
            guard.holds_whole_file() && guard.is_modified()
        };
        if unsaved {
            save::save_buffer(buffer, dispatch.clone());
        }
    }
    Ok(PluginActionOutcome::Done)
}
