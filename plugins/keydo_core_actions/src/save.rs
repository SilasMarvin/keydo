use keydo_core::action::KeydoAction;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::plugin::deps::anyhow;
use keydo_core::register_action;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::InputContext;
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
    const DESCRIPTION: &'static str = "Save all open buffers.";
    const CATEGORY: &'static str = "Core";
    type Params = ();
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(SaveAll, save_all);

fn save_buffer(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut InputContext<'_>,
) -> anyhow::Result<()> {
    editor.document.save_buffer(ctx.dispatch().clone());
    Ok(())
}

fn save_all(_payload: &(), ctx: &mut PluginExecutionContext) -> PluginResult {
    let dispatch = ctx.dispatch().clone();
    let buffers: Vec<_> = ctx.buffers().values().cloned().collect();
    for buffer in buffers {
        save::save_buffer(buffer, dispatch.clone());
    }
    Ok(())
}
