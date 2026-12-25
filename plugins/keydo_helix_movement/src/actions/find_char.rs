//! Find-char motions (`f`/`t`/`F`/`T`): the character typed next is the target.
//!
//! Each motion comes in two flavors: a normal-mode `Find*` that moves
//! the cursor ([`Movement::Move`]) and a select-mode `Extend*` that keeps the
//! anchor and extends the selection ([`Movement::Extend`]). The flavor is fixed
//! at the binding (one action type per mode), mirroring the rest of the keymap.
//!
//! A key that types no character, such as `Esc` or `Ctrl+c`, cancels, like vim's `f<Esc>`.

use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::movement::Movement;
use keydo_core::register_action;
use keydo_core::tui::widget::editor::Editor;

use super::count;
use crate::last_motion::make_motion;
use crate::motion::find_char;

/// Defines an action that applies the `$method` motion to the next character typed, with the
/// given `$behaviour`.
macro_rules! find_char_action {
    ($action:ident, $id:literal, $title:literal, $desc:literal, $behaviour:expr, $method:ident) => {
        #[doc = $desc]
        pub struct $action;

        impl Action for $action {
            const ID: &'static str = $id;
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $desc;
            const CATEGORY: &'static str = "Movement";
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
                    let count = count(ctx.read_only()).into();
                    make_motion(editor, ctx, $behaviour, move |editor, behaviour, _ctx| {
                        editor.transform_selection(|buffer, range| {
                            let text = buffer.rope().slice(..);
                            find_char::$method(text, range, ch, count, behaviour)
                        });
                    });
                    Ok(WidgetActionOutcome::done())
                }))
            }
    register_action!($action, in *, handler);
        };
    };
}

// ---- Find Next Char (`f`) ----

find_char_action!(
    FindNextChar,
    "keydo_helix_movement.find_next_char",
    "Find Next Character",
    "Move to the next occurrence of the next character typed.",
    Movement::Move,
    find_next_char
);

find_char_action!(
    ExtendToNextChar,
    "keydo_helix_movement.extend_to_next_char",
    "Extend to Next Character",
    "Extend the selection to the next occurrence of the next character typed.",
    Movement::Extend,
    find_next_char
);

// ---- Find Previous Char (`F`) ----

find_char_action!(
    FindPrevChar,
    "keydo_helix_movement.find_prev_char",
    "Find Previous Character",
    "Move to the previous occurrence of the next character typed.",
    Movement::Move,
    find_prev_char
);

find_char_action!(
    ExtendToPrevChar,
    "keydo_helix_movement.extend_to_prev_char",
    "Extend to Previous Character",
    "Extend the selection to the previous occurrence of the next character typed.",
    Movement::Extend,
    find_prev_char
);

// ---- Find Till Char (`t`) ----

find_char_action!(
    FindTillNextChar,
    "keydo_helix_movement.find_till_next_char",
    "Find Till Next Character",
    "Move to just before the next occurrence of the next character typed.",
    Movement::Move,
    find_till_char
);

find_char_action!(
    ExtendTillNextChar,
    "keydo_helix_movement.extend_till_next_char",
    "Extend Till Next Character",
    "Extend the selection to just before the next occurrence of the next character typed.",
    Movement::Extend,
    find_till_char
);

// ---- Till Previous Char (`T`) ----

find_char_action!(
    FindTillPrevChar,
    "keydo_helix_movement.find_till_prev_char",
    "Find Till Previous Character",
    "Move to just after the previous occurrence of the next character typed.",
    Movement::Move,
    till_prev_char
);

find_char_action!(
    ExtendTillPrevChar,
    "keydo_helix_movement.extend_till_prev_char",
    "Extend Till Previous Character",
    "Extend the selection to just after the previous occurrence of the next character typed.",
    Movement::Extend,
    till_prev_char
);
