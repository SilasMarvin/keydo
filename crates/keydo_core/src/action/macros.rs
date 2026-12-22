/// Registers an action's handler at link time.
///
/// Plugin and attachment actions take the form `register_action!(OpenFile,
/// FilesPlugin::open_file)`. A widget action specifies the modes in which it runs. For example,
/// this action works in every editor mode.
///
/// ```
/// use keydo_core::action::{Action, WidgetActionOutcome, WidgetTarget};
/// use keydo_core::context::{CtxMut, Of};
/// use keydo_core::register_action;
/// use keydo_core::tui::widget::editor::Editor;
///
/// struct Undo;
///
/// impl Action for Undo {
///     const ID: &'static str = "example.undo";
///     const TITLE: &'static str = "Undo";
///     const DESCRIPTION: &'static str = "Undo the last edit.";
///     const CATEGORY: &'static str = "Editing";
///     type Params = ();
///     type Target = WidgetTarget<Editor>;
/// }
///
/// register_action!(Undo, in *, undo);
///
/// fn undo(
///     editor: &mut Editor,
///     _: &(),
///     ctx: &mut CtxMut<'_, Of<Editor>>,
/// ) -> anyhow::Result<WidgetActionOutcome<Editor>> {
///     editor.undo(ctx.runtime());
///     Ok(WidgetActionOutcome::done())
/// }
/// ```
///
/// To restrict it to one mode, use `register_action!(Undo, in EditorNormal, undo)`.
/// Both forms implement [`WidgetActionIn`](crate::action::WidgetActionIn), so choose one
/// and register it in the crate that defines the action.
#[macro_export]
macro_rules! register_action {
    ($action:ty, in *, $handler:path) => {
        const _: () = {
            impl<M> $crate::action::WidgetActionIn<M> for $action where
                M: $crate::mode::Mode<Widget = $crate::__private::WidgetOf<$action>>
            {
            }

            $crate::__private::inventory::submit! {
                $crate::__private::Registration::widget(|actions, _| {
                    $crate::__private::register_any_mode::<$action>(actions, $handler)
                })
            }
        };
    };
    ($action:ty, in $mode:ty, $handler:path) => {
        const _: () = {
            impl $crate::action::WidgetActionIn<$mode> for $action {}

            $crate::__private::inventory::submit! {
                $crate::__private::Registration::widget(|actions, _| {
                    $crate::__private::register_in::<$action, $mode>(actions, $handler)
                })
            }
        };
    };
    ($action:ty, $handler:path) => {
        $crate::__private::inventory::submit! {
            $crate::__private::Registration::direct::<
                <$action as $crate::action::Action>::Target,
            >(|actions, handlers| {
                $crate::__private::register::<$action>(actions, handlers, $handler)
            })
        }
    };
}
