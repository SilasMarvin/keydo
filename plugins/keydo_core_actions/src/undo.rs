use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::editor::Editor;

pub struct Undo;

impl KeydoAction for Undo {
    const ID: &'static str = "keydo_core_actions.undo";
    const TITLE: &'static str = "Undo";
    const DESCRIPTION: &'static str = "Undo the last edit on the focused buffer.";
    const CATEGORY: &'static str = "Core";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(Undo, *, undo);

fn undo(
    editor: &mut Editor,
    _payload: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> WidgetActionResult<Editor> {
    editor.undo(ctx.runtime());
    Ok(WidgetActionOutcome::Done)
}
