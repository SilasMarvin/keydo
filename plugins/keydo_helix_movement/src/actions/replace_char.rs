//! Replace-char edit (`r`): the character typed next is the replacement.
//!
//! One action serves both normal and select modes: the replacement is
//! length-preserving so the selection stays where it was (no `Extend*`
//! variant needed). The plugin's select-mode keymap binds the same action.

use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::register_action;
use keydo_core::tui::widget::editor::Editor;

use super::count;
use crate::edit::replace_with_char;

/// Replace the char (or count graphemes) under the cursor with the next
/// typed character. Each char in a non-empty selection becomes one copy.
pub struct ReplaceChar;

impl Action for ReplaceChar {
    const ID: &'static str = "keydo_helix_movement.replace_char";
    const TITLE: &'static str = "Replace Character";
    const DESCRIPTION: &'static str = "Replace every character selected with the next one typed.";
    const CATEGORY: &'static str = "Editing";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

const _: () = {
    fn handler(
        _editor: &mut Editor,
        _params: &(),
        _ctx: &mut CtxMut<'_, Of<Editor>>,
    ) -> anyhow::Result<WidgetActionOutcome<Editor>> {
        Ok(WidgetActionOutcome::read_char(|editor: &mut Editor, ch, ctx| {
            replace_with_char(editor, ch, count(ctx.read_only()).into(), ctx.runtime());
            Ok(WidgetActionOutcome::done())
        }))
    }
    register_action!(ReplaceChar, in *, handler);
};
