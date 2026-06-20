//! Find-char motions (`f`/`t`/`F`/`T`) on the keystream-claim mechanism.
//!
//! Each motion is a single **trigger** action (e.g. [`FindNextChar`]) bound to
//! the key. The runner runs it synchronously the instant its binding resolves,
//! and it returns [`WidgetActionOutcome::ClaimKeys`] to claim the keystream: the next
//! key becomes the target char. The claim mirrors a widget action handler — it
//! receives `&mut Editor` and performs the motion directly, synchronously, in
//! input order (the runner runs it like any other key-derived effect, so it
//! stays correctly ordered against surrounding keys). The count prefix (`3f`) is
//! captured at trigger time and moved into the claim.
//!
//! Each motion comes in two flavors: a normal-mode `Find*`/`Till*` that moves
//! the cursor ([`Movement::Move`]) and a select-mode `Extend*` that keeps the
//! anchor and extends the selection ([`Movement::Extend`]). The flavor is fixed
//! at the binding (one action type per mode), mirroring the rest of the keymap.
//!
//! Only a bare character is a valid target. A modified chord (`Ctrl+c`, which
//! arrives as `Char('c')` since only Shift is folded into the char) or a
//! non-char key (`Esc`) cancels, like vim's `f<Esc>`. One key resolves a find
//! either way.

use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::movement::Movement;
use keydo_core::plugin::deps::crossterm::event::KeyCode;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::Flow;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::editor::Editor;

use super::count;

/// Defines a find-char trigger action: it claims the keystream, then applies the
/// `$method` editor motion to the next bare char with the given `$behaviour`.
macro_rules! find_char_action {
    ($action:ident, $id:literal, $title:literal, $desc:literal, $behaviour:expr, $method:ident) => {
        #[doc = $desc]
        pub struct $action;

        impl KeydoAction for $action {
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
                _id: WidgetId,
                _params: &(),
                ctx: &mut InputContext<'_>,
            ) -> WidgetActionResult<Editor> {
                let count = count(ctx);
                Ok(WidgetActionOutcome::claim(move |editor: &mut Editor, _ctx, chord| {
                    if let KeyCode::Char(ch) = chord.code
                        && chord.modifiers.is_empty()
                    {
                        editor.$method(ch, count, $behaviour);
                    }
                    Flow::Done
                }))
            }
    register_widget_action_in!($action, *, handler);
        };
    };
}

// ---- Find Next Char (`f`) ----

find_char_action!(
    FindNextChar,
    "keydo_helix_movement.find_next_char",
    "Find Next Char",
    "Move to the next occurrence of the next character typed.",
    Movement::Move,
    find_next_char
);

find_char_action!(
    ExtendFindNextChar,
    "keydo_helix_movement.extend_find_next_char",
    "Extend To Next Char",
    "Extend the selection to the next occurrence of the next character typed.",
    Movement::Extend,
    find_next_char
);

// ---- Find Previous Char (`F`) ----

find_char_action!(
    FindPrevChar,
    "keydo_helix_movement.find_prev_char",
    "Find Previous Char",
    "Move to the previous occurrence of the next character typed.",
    Movement::Move,
    find_prev_char
);

find_char_action!(
    ExtendFindPrevChar,
    "keydo_helix_movement.extend_find_prev_char",
    "Extend To Previous Char",
    "Extend the selection to the previous occurrence of the next character typed.",
    Movement::Extend,
    find_prev_char
);

// ---- Find Till Char (`t`) ----

find_char_action!(
    FindTillChar,
    "keydo_helix_movement.find_till_char",
    "Find Till Char",
    "Move to just before the next occurrence of the next character typed.",
    Movement::Move,
    find_till_char
);

find_char_action!(
    ExtendFindTillChar,
    "keydo_helix_movement.extend_find_till_char",
    "Extend Till Char",
    "Extend the selection to just before the next occurrence of the next character typed.",
    Movement::Extend,
    find_till_char
);

// ---- Till Previous Char (`T`) ----

find_char_action!(
    TillPrevChar,
    "keydo_helix_movement.till_prev_char",
    "Till Previous Char",
    "Move to just after the previous occurrence of the next character typed.",
    Movement::Move,
    till_prev_char
);

find_char_action!(
    ExtendTillPrevChar,
    "keydo_helix_movement.extend_till_prev_char",
    "Extend Till Previous Char",
    "Extend the selection to just after the previous occurrence of the next character typed.",
    Movement::Extend,
    till_prev_char
);
