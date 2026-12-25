use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::format;
use keydo_core::register_action;
use keydo_core::tui::widget::editor::Editor;

pub struct FormatBuffer;

impl Action for FormatBuffer {
    const ID: &'static str = "keydo_core_actions.format_buffer";
    const TITLE: &'static str = "Format Buffer";
    const DESCRIPTION: &'static str =
        "Format the focused buffer with its language's formatter, without saving.";
    const CATEGORY: &'static str = "Editing";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(FormatBuffer, in *, format_buffer);

fn format_buffer(
    editor: &mut Editor,
    _: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    format::request_format(editor.document().buffer(), ctx);
    Ok(WidgetActionOutcome::done())
}
