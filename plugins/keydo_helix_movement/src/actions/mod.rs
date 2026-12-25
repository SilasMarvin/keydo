//! Widget actions for helix-style movement.
//!
//! Every action targets the editor widget and is registered for all editor
//! modes (the mode-gating happens in the keymap layer), so users can rebind
//! any of them in whichever mode they like.

use keydo_core::action::KeyChoices;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::context::Windowed;
use keydo_core::movement::Movement;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::selection::Range;
use keydo_core::tui::widget::editor::Editor;
use ropey::RopeSlice;

use crate::last_motion::make_motion;

pub mod case;
pub mod edit;
pub mod extend;
pub mod find_char;
pub mod goto_object;
pub mod increment;
pub mod indent;
pub mod modes;
pub mod movement;
pub mod replace_char;
pub mod selection;
pub mod surround;
pub mod syntax;
pub mod textobject;
pub mod view;

pub use case::*;
pub use edit::*;
pub use extend::*;
pub use find_char::*;
pub use goto_object::*;
pub use increment::*;
pub use indent::*;
pub use modes::*;
pub use movement::*;
pub use replace_char::*;
pub use selection::*;
pub use surround::*;
pub use syntax::*;
pub use textobject::*;
pub use view::*;

/// Define a unit-payload editor action, register it for all editor modes,
/// and handle it with the inline body. The handler returns `Ok(())` after
/// the body runs, so fallible calls in the body use `?`.
#[rustfmt::skip] // rustfmt mis-indents the `register_action!` statement.
macro_rules! editor_action {
    // Two more names take where the editor is drawn and its mode; drawn nowhere, it does nothing.
    ($action:ident, $id:expr, $title:expr, $desc:expr, $category:expr,
     |$editor:ident, $ctx:ident, $area:ident, $mode:ident| $body:expr) => {
        $crate::actions::editor_action!($action, $id, $title, $desc, $category, |$editor, $ctx| {
            let $mode = Some($ctx.mode());
            if let Some($area) = $ctx.area() {
                $body
            }
        });
    };
    ($action:ident, $id:expr, $title:expr, $desc:expr, $category:expr,
     |$editor:ident, $ctx:ident| $body:expr) => {
        pub struct $action;

        impl ::keydo_core::action::Action for $action {
            const ID: &'static str = $id;
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $desc;
            const CATEGORY: &'static str = $category;
            type Params = ();
            type Target =
                ::keydo_core::action::WidgetTarget<::keydo_core::tui::widget::editor::Editor>;
        }

        const _: () = {
            fn handler(
                $editor: &mut ::keydo_core::tui::widget::editor::Editor,
                _payload: &(),
                $ctx: &mut ::keydo_core::context::CtxMut<
                    '_,
                    ::keydo_core::context::Of<::keydo_core::tui::widget::editor::Editor>,
                >,
            ) -> ::anyhow::Result<::keydo_core::action::WidgetActionOutcome<::keydo_core::tui::widget::editor::Editor>> {
                $body;
                Ok(::keydo_core::action::WidgetActionOutcome::done())
            }
            ::keydo_core::register_action!($action, in *, handler);
        };
    };
}

pub(crate) use editor_action;

/// The keybind's count prefix as the editor wrappers' `u16`, defaulting to 1.
pub(crate) fn count<S: Windowed>(ctx: Ctx<'_, S>) -> u16 {
    ctx.pending_keys().count.map_or(1, |count| count.get().min(u16::MAX as usize) as u16)
}

/// Moves every range by `motion` as many times as the count prefix, or to the place it counts to.
pub(crate) fn move_counted(
    editor: &mut Editor,
    ctx: Ctx<'_, Of<Editor>>,
    motion: fn(RopeSlice<'_>, Range, usize, Movement) -> Range,
    behaviour: Movement,
) {
    let count = count(ctx).into();
    editor.transform_selection(|buffer, range| {
        motion(buffer.rope().slice(..), range, count, behaviour)
    });
}

/// Moves every range by paragraphs, as many as the count prefix, and keeps that to be repeated.
pub(crate) fn move_by_paragraph(
    editor: &mut Editor,
    ctx: &mut CtxMut<'_, Of<Editor>>,
    motion: fn(RopeSlice<'_>, Range, usize, Movement) -> Range,
    behaviour: Movement,
) {
    let count = count(ctx.read_only()).into();
    make_motion(editor, ctx, behaviour, move |editor, behaviour, _ctx| {
        editor.transform_selection(|buffer, range| {
            motion(buffer.rope().slice(..), range, count, behaviour)
        });
    });
}

/// Moves every range to the place `motion` finds.
pub(crate) fn go_to(
    editor: &mut Editor,
    motion: fn(RopeSlice<'_>, Range, Movement) -> Range,
    behaviour: Movement,
) {
    editor.transform_selection(|buffer, range| motion(buffer.rope().slice(..), range, behaviour));
}

/// Puts the cursor where the buffer was last edited, on the jump list; the selection reaches it
/// when `extend`.
pub(crate) fn goto_last_edit(editor: &mut Editor, ctx: &mut CtxMut<'_, Of<Editor>>, extend: bool) {
    let selection = {
        let buffer = editor.document().buffer().read();
        let text = buffer.rope().slice(..);
        buffer.last_edit().map(|edit| {
            let selection = editor.document().selection().clone();
            selection.transform(|range| range.put_cursor(text, edit.position, extend))
        })
    };
    match selection {
        Some(selection) => keydo_jump_list::jump(&mut ctx.in_window_mut(), editor, |editor| {
            editor.set_selection(selection);
        }),
        None => {
            let notice = Notification::info("This buffer has not been edited");
            ctx.dispatch().dispatch_event::<UserNotification>(notice);
        }
    }
}

/// Lists the delimiters typed most often, each standing for what `value` makes of it.
pub(crate) fn list_delimiters<T>(
    choices: KeyChoices<T>,
    value: impl Fn(char) -> T,
) -> KeyChoices<T> {
    [
        ('(', "Parentheses"),
        ('[', "Square Brackets"),
        ('{', "Curly Braces"),
        ('<', "Angle Brackets"),
        ('"', "Double Quotes"),
        ('\'', "Single Quotes"),
        ('`', "Backticks"),
    ]
    .into_iter()
    .fold(choices, |choices, (delimiter, title)| choices.key(delimiter, title, value(delimiter)))
}
