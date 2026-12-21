/// Registers an action's handler at link time.
///
/// ```ignore
/// register_action!(OpenFile, FilesPlugin::open_file);   // a plugin or attachment action
/// register_action!(MoveDown, in EditorNormal, move_down); // a widget action, in one mode
/// register_action!(MoveDown, in *, move_down);            // a widget action, in every mode
/// ```
///
/// The widget forms implement [`WidgetActionIn`](crate::action::WidgetActionIn) for the action, so
/// they must be written in the action's crate, and one action cannot take both.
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
