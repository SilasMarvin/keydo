//! The actions Vim's keys run. Each is one command whatever the mode: a motion moves the cursor,
//! extends a visual selection or ends an operator.

pub mod change;
pub mod insert;
pub mod motion;
pub mod operator;
pub mod search;
pub mod view;
pub mod visual;

pub use change::*;
pub use insert::*;
pub use motion::*;
pub use operator::*;
pub use search::*;
pub use view::*;
pub use visual::*;

/// Defines an editor action with no parameters that runs `$body`, for all editor modes.
#[rustfmt::skip] // rustfmt mis-indents the `register_action!` statement.
macro_rules! editor_action {
    ($action:ident, $id:literal, $title:literal, $desc:literal, $category:literal,
     |$editor:ident, $ctx:ident| $body:expr) => {
        $crate::actions::editor_action!(
            $action, $id, $title, $desc, $category,
            outcome |$editor, $ctx| {
                $body;
                ::keydo_core::action::WidgetActionOutcome::done()
            }
        );
    };
    // The body gives the outcome, to wait for another key.
    ($action:ident, $id:literal, $title:literal, $desc:literal, $category:literal,
     outcome |$editor:ident, $ctx:ident| $body:expr) => {
        $crate::actions::editor_action!(
            @define pub, true, $action, $id, $title, $desc, $category, |$editor, $ctx| $body
        );
    };
    (@define $vis:vis, $searchable:literal, $action:ident, $id:literal, $title:literal,
     $desc:literal, $category:literal, |$editor:ident, $ctx:ident| $body:expr) => {
        #[doc = $desc]
        $vis struct $action;

        impl ::keydo_core::action::Action for $action {
            const ID: &'static str = concat!("keydo_vim_movement.", $id);
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $desc;
            const CATEGORY: &'static str = $category;
            const SEARCHABLE: bool = $searchable;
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
                Ok($body)
            }
            ::keydo_core::register_action!($action, in *, handler);
        };
    };
}

pub(crate) use editor_action;

/// Defines an action that only the plugin itself sends.
macro_rules! internal_action {
    ($action:ident, $id:literal, $title:literal, $desc:literal, $category:literal,
     |$editor:ident, $ctx:ident| $body:expr) => {
        $crate::actions::editor_action!(
            @define pub(crate), false, $action, $id, $title, $desc, $category,
            |$editor, $ctx| {
                $body;
                ::keydo_core::action::WidgetActionOutcome::done()
            }
        );
    };
}

pub(crate) use internal_action;
