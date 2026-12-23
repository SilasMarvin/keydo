//! Actions on an editor whose cursor sits between characters.

pub mod clipboard;
pub mod edit;
pub mod movement;

pub use clipboard::*;
pub use edit::*;
pub use movement::*;

/// Define an editor action with no parameters whose handler is the inline body.
#[rustfmt::skip] // rustfmt mis-indents the `register_action!` statement.
macro_rules! editor_action {
    ($action:ident, $id:literal, $title:literal, $desc:literal, $category:literal,
     |$editor:ident, $ctx:ident| $body:expr) => {
        pub struct $action;

        impl ::keydo_core::action::Action for $action {
            const ID: &'static str = concat!("keydo_simple_movement.", $id);
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $desc;
            const CATEGORY: &'static str = $category;
            type Params = ();
            type Target =
                ::keydo_core::action::WidgetTarget<::keydo_core::tui::widget::editor::Editor>;
        }

        const _: () = {
            use ::keydo_core::action::WidgetActionOutcome;
            use ::keydo_core::context::CtxMut;
            use ::keydo_core::context::Of;
            use ::keydo_core::tui::widget::editor::Editor;

            fn handler(
                $editor: &mut Editor,
                _: &(),
                $ctx: &mut CtxMut<'_, Of<Editor>>,
            ) -> ::anyhow::Result<WidgetActionOutcome<Editor>> {
                $body;
                Ok(WidgetActionOutcome::done())
            }
            ::keydo_core::register_action!($action, in $crate::Editing, handler);
        };
    };
}

pub(crate) use editor_action;
