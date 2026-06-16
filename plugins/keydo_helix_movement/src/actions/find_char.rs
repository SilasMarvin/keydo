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
use keydo_core::tui::widget::widget_claim;

use super::count;

// ---- Find Next Char (`f`) ----

/// Claims the keystream and moves to the next occurrence of the next char typed.
pub struct FindNextChar;

impl KeydoAction for FindNextChar {
    const ID: &'static str = "keydo_helix_movement.find_next_char";
    const TITLE: &'static str = "Find Next Char";
    const DESCRIPTION: &'static str = "Move to the next occurrence of the next character typed.";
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
    ) -> WidgetActionResult {
        let count = count(ctx);
        Ok(WidgetActionOutcome::ClaimKeys(widget_claim::<Editor>(move |editor, _ctx, chord| {
            if let KeyCode::Char(ch) = chord.code
                && chord.modifiers.is_empty()
            {
                editor.find_next_char(ch, count, Movement::Move);
            }
            Flow::Done
        })))
    }
    register_widget_action_in!(FindNextChar, *, handler);
};

// ---- Find Previous Char (`F`) ----

/// Claims the keystream and moves to the previous occurrence of the next char.
pub struct FindPrevChar;

impl KeydoAction for FindPrevChar {
    const ID: &'static str = "keydo_helix_movement.find_prev_char";
    const TITLE: &'static str = "Find Previous Char";
    const DESCRIPTION: &'static str =
        "Move to the previous occurrence of the next character typed.";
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
    ) -> WidgetActionResult {
        let count = count(ctx);
        Ok(WidgetActionOutcome::ClaimKeys(widget_claim::<Editor>(move |editor, _ctx, chord| {
            if let KeyCode::Char(ch) = chord.code
                && chord.modifiers.is_empty()
            {
                editor.find_prev_char(ch, count, Movement::Move);
            }
            Flow::Done
        })))
    }
    register_widget_action_in!(FindPrevChar, *, handler);
};

// ---- Find Till Char (`t`) ----

/// Claims the keystream and moves to just before the next occurrence of the char.
pub struct FindTillChar;

impl KeydoAction for FindTillChar {
    const ID: &'static str = "keydo_helix_movement.find_till_char";
    const TITLE: &'static str = "Find Till Char";
    const DESCRIPTION: &'static str =
        "Move to just before the next occurrence of the next character typed.";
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
    ) -> WidgetActionResult {
        let count = count(ctx);
        Ok(WidgetActionOutcome::ClaimKeys(widget_claim::<Editor>(move |editor, _ctx, chord| {
            if let KeyCode::Char(ch) = chord.code
                && chord.modifiers.is_empty()
            {
                editor.find_till_char(ch, count, Movement::Move);
            }
            Flow::Done
        })))
    }
    register_widget_action_in!(FindTillChar, *, handler);
};

// ---- Till Previous Char (`T`) ----

/// Claims the keystream and moves to just after the previous occurrence of the char.
pub struct TillPrevChar;

impl KeydoAction for TillPrevChar {
    const ID: &'static str = "keydo_helix_movement.till_prev_char";
    const TITLE: &'static str = "Till Previous Char";
    const DESCRIPTION: &'static str =
        "Move to just after the previous occurrence of the next character typed.";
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
    ) -> WidgetActionResult {
        let count = count(ctx);
        Ok(WidgetActionOutcome::ClaimKeys(widget_claim::<Editor>(move |editor, _ctx, chord| {
            if let KeyCode::Char(ch) = chord.code
                && chord.modifiers.is_empty()
            {
                editor.till_prev_char(ch, count, Movement::Move);
            }
            Flow::Done
        })))
    }
    register_widget_action_in!(TillPrevChar, *, handler);
};
