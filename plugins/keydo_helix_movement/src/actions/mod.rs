//! Widget actions for helix-style movement.
//!
//! Every action targets the editor widget and is registered for all editor
//! modes (the mode-gating happens in the keymap layer), so users can rebind
//! any of them in whichever mode they like.

pub mod case;
pub mod edit;
pub mod extend;
pub mod find_char;
pub mod increment;
pub mod indent;
pub mod modes;
pub mod movement;
pub mod replace_char;
pub mod selection;
pub mod syntax;
pub mod view;

pub use case::*;
pub use edit::*;
pub use extend::*;
pub use find_char::*;
pub use increment::*;
pub use indent::*;
pub use modes::*;
pub use movement::*;
pub use replace_char::*;
pub use selection::*;
pub use syntax::*;
pub use view::*;

/// Define a unit-payload editor action, register it for all editor modes,
/// and handle it with the inline body. The handler returns `Ok(())` after
/// the body runs, so fallible calls in the body use `?`.
#[rustfmt::skip] // rustfmt mis-indents the `register_widget_action_in!` statement.
macro_rules! editor_action {
    // With three more names the action is handed where the editor is drawn, its mode and its
    // window's view, and does nothing without the area and the view.
    ($action:ident, $id:literal, $title:literal, $desc:literal, $category:literal,
     |$editor:ident, $ctx:ident, $area:ident, $mode:ident, $view:ident| $body:expr) => {
        $crate::actions::editor_action!($action, $id, $title, $desc, $category, |$editor, $ctx| {
            let $mode = $ctx.mode();
            if let (Some($area), Some($view)) = ($ctx.area(), &$ctx.view()) {
                $body
            }
        });
    };
    ($action:ident, $id:literal, $title:literal, $desc:literal, $category:literal,
     |$editor:ident, $ctx:ident| $body:expr) => {
        pub struct $action;

        impl ::keydo_core::action::KeydoAction for $action {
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
                _widget_id: ::keydo_core::tui::widget::WidgetId,
                _payload: &(),
                $ctx: &mut dyn ::keydo_core::context::ExecutionContext,
            ) -> ::keydo_core::action::WidgetActionResult<::keydo_core::tui::widget::editor::Editor> {
                $body;
                Ok(::keydo_core::action::WidgetActionOutcome::Done)
            }
            ::keydo_core::register_widget_action_in!($action, *, handler);
        };
    };
}

pub(crate) use editor_action;

/// The keybind's count prefix as the editor wrappers' `u16`, defaulting to 1.
pub(crate) fn count(ctx: &dyn keydo_core::context::ExecutionContext) -> u16 {
    ctx.view()
        .and_then(|view| view.window().pending_keys().count)
        .map_or(1, |count| count.get().min(u16::MAX as usize) as u16)
}
