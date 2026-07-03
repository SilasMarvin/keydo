use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::editor::Editor;

pub struct Redo;

impl KeydoAction for Redo {
    const ID: &'static str = "keydo_core_actions.redo";
    const TITLE: &'static str = "Redo";
    const DESCRIPTION: &'static str = "Redo the most recently undone edit on the focused buffer.";
    const CATEGORY: &'static str = "Core";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(Redo, *, redo);

fn redo(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut InputContext<'_>,
) -> WidgetActionResult<Editor> {
    editor.redo(ctx.runtime());
    Ok(WidgetActionOutcome::Done)
}
