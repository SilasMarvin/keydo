//! Replace-char edit (`r`) on the keystream-claim mechanism.
//!
//! The trigger action ([`ReplaceChar`]) captures the count prefix and claims
//! the keystream: the next bare key is the replacement character. The claim
//! calls [`Editor::replace_with_char`] and releases.
//!
//! One action serves both normal and select modes: the replacement is
//! length-preserving so the selection stays where it was (no `Extend*`
//! variant needed). The plugin's select-mode keymap binds the same action.

use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::deps::crossterm::event::KeyCode;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::Flow;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::editor::Editor;

use super::count;

/// Replace the char (or count graphemes) under the cursor with the next
/// typed character. Each char in a non-empty selection becomes one copy.
pub struct ReplaceChar;

impl KeydoAction for ReplaceChar {
    const ID: &'static str = "keydo_helix_movement.replace_char";
    const TITLE: &'static str = "Replace Char";
    const DESCRIPTION: &'static str = "Replace the char under the cursor (or each char in the selection) with the next typed character.";
    const CATEGORY: &'static str = "Editing";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

const _: () = {
    fn handler(
        _editor: &mut Editor,
        _id: WidgetId,
        _params: &(),
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) -> WidgetActionResult<Editor> {
        let count = count(ctx);
        Ok(WidgetActionOutcome::claim(move |editor: &mut Editor, ctx, chord| {
            if let KeyCode::Char(ch) = chord.code
                && chord.modifiers.is_empty()
            {
                editor.replace_with_char(ch, count, ctx.runtime());
            }
            Flow::Done
        }))
    }
    register_widget_action_in!(ReplaceChar, *, handler);
};
