//! Toggling comments, in the language at each selection.

use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::comment::CommentStyle;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::register_action;
use keydo_core::tui::widget::editor::Editor;
use keydo_stdx::error::with_causes;

const CATEGORY: &str = "Editing";

pub struct ToggleComments;

impl Action for ToggleComments {
    const ID: &'static str = "keydo_core_actions.toggle_comments";
    const TITLE: &'static str = "Toggle Comments";
    const DESCRIPTION: &'static str = "Comment or uncomment the selected lines, with line \
                                       comments where the language has them.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(ToggleComments, in *, toggle_comments);

fn toggle_comments(
    editor: &mut Editor,
    _: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    toggle(editor, CommentStyle::Either, ctx)
}

pub struct ToggleLineComments;

impl Action for ToggleLineComments {
    const ID: &'static str = "keydo_core_actions.toggle_line_comments";
    const TITLE: &'static str = "Toggle Line Comments";
    const DESCRIPTION: &'static str = "Comment or uncomment the selected lines with line \
                                       comments, leaving block comments in them alone.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(ToggleLineComments, in *, toggle_line_comments);

fn toggle_line_comments(
    editor: &mut Editor,
    _: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    toggle(editor, CommentStyle::Line, ctx)
}

pub struct ToggleBlockComments;

impl Action for ToggleBlockComments {
    const ID: &'static str = "keydo_core_actions.toggle_block_comments";
    const TITLE: &'static str = "Toggle Block Comments";
    const DESCRIPTION: &'static str = "Put a block comment around each selection, or the line a \
                                       bare cursor is on, or take it out.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(ToggleBlockComments, in *, toggle_block_comments);

fn toggle_block_comments(
    editor: &mut Editor,
    _: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    toggle(editor, CommentStyle::Block, ctx)
}

fn toggle(
    editor: &mut Editor,
    style: CommentStyle,
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    if let Err(error) = editor.toggle_comments(style, &ctx.config().editor, ctx.runtime()) {
        let warning = Notification::warning(with_causes(&error));
        ctx.dispatch().dispatch_event::<UserNotification>(warning);
    }
    Ok(WidgetActionOutcome::done())
}
