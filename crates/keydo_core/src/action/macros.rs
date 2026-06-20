/// Macro helper to register a widget action for a specific mode at link time.
/// This both implements `WidgetActionIn<Mode>` and submits a binding to the inventory
/// so the registrar can discover it without manual `.in_mode` calls.
#[macro_export]
macro_rules! register_widget_action_in {
    ($action:ty, *, $handler:path) => {
        #[allow(non_upper_case_globals)]
        const _: () = {
            // Compile-time guardrails: ensure the action target maps to a widget type.
            fn _asserts()
            where
                $action: $crate::action::KeydoAction,
                <$action as $crate::action::KeydoAction>::Target: $crate::action::WidgetTargetOf,
            {
            }
            let _ = _asserts;

            impl<M> $crate::action::WidgetActionIn<M> for $action
            where
                M: $crate::mode::Mode<
                    Widget = <<$action as $crate::action::KeydoAction>::Target as $crate::action::WidgetTargetOf>::Widget,
                >,
                <$action as $crate::action::KeydoAction>::Target: $crate::action::WidgetTargetOf,
            {
            }

            $crate::action::__inventory::submit! {
                $crate::action::WidgetActionRegistration {
                    register: |builder: &mut $crate::action::ActionRegistryBuilder| {
                        let trampoline = $crate::action::WidgetActionHandler(::std::sync::Arc::new(
                            move |widget: &mut dyn $crate::tui::widget::Focusable,
                                  widget_id: $crate::tui::widget::WidgetId,
                                  payload: &(dyn ::std::any::Any + Send + Sync),
                                  ctx: &mut $crate::tui::widget::InputContext<'_>| {
                                let Some(payload) = payload.downcast_ref::<<$action as $crate::action::KeydoAction>::Params>() else {
                                    return Err($crate::action::__anyhow::anyhow!(
                                        "Action payload type mismatch for {}",
                                        <$action as $crate::action::KeydoAction>::ID
                                    ));
                                };
                                let widget_any = widget as &mut dyn ::std::any::Any;
                                let Some(widget) = widget_any.downcast_mut::<<<$action as $crate::action::KeydoAction>::Target as $crate::action::WidgetTargetOf>::Widget>() else {
                                    return Err($crate::action::__anyhow::anyhow!(
                                        "Widget type mismatch for {}",
                                        <$action as $crate::action::KeydoAction>::ID
                                    ));
                                };
                                // Pin the handler's outcome to the action's target widget so a
                                // mismatched return type is a compile error, then erase for the runner.
                                let outcome: $crate::action::WidgetActionOutcome<
                                    <<$action as $crate::action::KeydoAction>::Target as $crate::action::WidgetTargetOf>::Widget,
                                > = $handler(widget, widget_id, payload, ctx)?;
                                Ok(outcome.erase())
                            },
                        ));

                        builder
                            .register_widget_action::<$action>(
                                trampoline,
                                vec![$crate::action::WidgetActionBinding {
                                    mode: None,
                                    widget_type: ::std::any::TypeId::of::<<<$action as $crate::action::KeydoAction>::Target as $crate::action::WidgetTargetOf>::Widget>(),
                                }],
                            )?
                            ;
                        Ok(())
                    },
                }
            }
        };
    };
    ($action:ty, $mode:ty, $handler:path) => {
        #[allow(non_upper_case_globals)]
        const _: () = {
            // Compile-time guardrails: ensure the action, mode, and widget target types match.
            fn _asserts()
            where
                $action: $crate::action::KeydoAction,
                $action: $crate::action::WidgetActionIn<$mode>,
                <$action as $crate::action::KeydoAction>::Target: $crate::action::WidgetTargetOf,
                $mode: $crate::mode::Mode<
                    Widget = <<$action as $crate::action::KeydoAction>::Target as $crate::action::WidgetTargetOf>::Widget,
                >,
            {
            }
            let _ = _asserts;

            impl $crate::action::WidgetActionIn<$mode> for $action {}

            $crate::action::__inventory::submit! {
                $crate::action::WidgetActionRegistration {
                    register: |builder: &mut $crate::action::ActionRegistryBuilder| {
                        let trampoline = $crate::action::WidgetActionHandler(::std::sync::Arc::new(
                            move |widget: &mut dyn $crate::tui::widget::Focusable,
                                  widget_id: $crate::tui::widget::WidgetId,
                                  payload: &(dyn ::std::any::Any + Send + Sync),
                                  ctx: &mut $crate::tui::widget::InputContext<'_>| {
                                let Some(payload) = payload.downcast_ref::<<$action as $crate::action::KeydoAction>::Params>() else {
                                    return Err($crate::action::__anyhow::anyhow!(
                                        "Action payload type mismatch for {}",
                                        <$action as $crate::action::KeydoAction>::ID
                                    ));
                                };
                                let widget_any = widget as &mut dyn ::std::any::Any;
                                let Some(widget) = widget_any.downcast_mut::<<<$action as $crate::action::KeydoAction>::Target as $crate::action::WidgetTargetOf>::Widget>() else {
                                    return Err($crate::action::__anyhow::anyhow!(
                                        "Widget type mismatch for {}",
                                        <$action as $crate::action::KeydoAction>::ID
                                    ));
                                };
                                // Pin the handler's outcome to the action's target widget so a
                                // mismatched return type is a compile error, then erase for the runner.
                                let outcome: $crate::action::WidgetActionOutcome<
                                    <<$action as $crate::action::KeydoAction>::Target as $crate::action::WidgetTargetOf>::Widget,
                                > = $handler(widget, widget_id, payload, ctx)?;
                                Ok(outcome.erase())
                            },
                        ));

                        builder
                            .register_widget_action::<$action>(
                                trampoline,
                                vec![$crate::action::WidgetActionBinding {
                                    mode: Some($crate::mode::ModeId::new(
                                        <$mode as $crate::mode::Mode>::ID,
                                    )),
                                    widget_type: ::std::any::TypeId::of::<<$mode as $crate::mode::Mode>::Widget>(),
                                }],
                            )?
                            ;
                        Ok(())
                    },
                }
            }
        };
    };
}

/// Macro to register a plugin action via inventory. This mirrors `register_widget_action_in!` and
/// keeps handler registration out of `PluginRegistrar::setup`.
#[macro_export]
macro_rules! register_action {
    ($action:ty, $handler:path) => {
        #[allow(non_upper_case_globals)]
        const _: () = {
            fn _asserts()
            where
                $action: $crate::action::KeydoAction,
                <$action as $crate::action::KeydoAction>::Target: $crate::action::PluginTargetOf,
            {
            }
            let _ = _asserts;
            type __Plugin =
                <<$action as $crate::action::KeydoAction>::Target as $crate::action::PluginTargetOf>::Plugin;

            $crate::plugin::__inventory::submit! {
                $crate::plugin::PluginActionRegistration {
                    plugin: ::std::any::TypeId::of::<__Plugin>(),
                    register: |registrar_ptr: *mut ()| {
                        // SAFETY: inventory filters by plugin TypeId before invoking the register fn.
                        let registrar = unsafe {
                            &mut *(registrar_ptr
                                as *mut $crate::plugin::PluginRegistrar<'_, __Plugin>)
                        };
                        registrar.register_typed_action::<$action, _, _>($handler)
                    },
                }
            }
        };
    };
}
