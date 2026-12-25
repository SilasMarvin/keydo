use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::register_action;
use keydo_core::tui::widget::document;
use keydo_core::tui::widget::editor::Editor;

use crate::CoreActionsPlugin;

pub struct RefreshBuffer;

impl Action for RefreshBuffer {
    const ID: &'static str = "keydo_core_actions.refresh_buffer";
    const TITLE: &'static str = "Refresh Buffer";
    const DESCRIPTION: &'static str =
        "Reload the focused buffer from disk. Undo brings back what it replaced.";
    const CATEGORY: &'static str = "Buffers";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(RefreshBuffer, in *, refresh_buffer);

pub struct RefreshAllBuffers;

impl Action for RefreshAllBuffers {
    const ID: &'static str = "keydo_core_actions.refresh_all_buffers";
    const TITLE: &'static str = "Refresh All Buffers";
    const DESCRIPTION: &'static str =
        "Reload every open file from disk. Undo brings back what each replaced.";
    const CATEGORY: &'static str = "Buffers";
    type Params = ();
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(RefreshAllBuffers, refresh_all);

fn refresh_buffer(
    editor: &mut Editor,
    _payload: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    document::refresh::refresh_buffer(editor.document().buffer(), ctx.runtime(), ctx.dispatch());
    Ok(WidgetActionOutcome::done())
}

fn refresh_all(
    _: &mut CoreActionsPlugin,
    _payload: &(),
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    let dispatch = ctx.dispatch();
    let runtime = ctx.runtime();
    for buffer in ctx.buffers().values() {
        document::refresh::refresh_buffer(&buffer, runtime, dispatch);
    }
    Ok(())
}
