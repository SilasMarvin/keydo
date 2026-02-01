use std::sync::Arc;

use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::context::ExecutionContext;
use keydo_core::keymap::LayerId;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::window::WindowOps;

use crate::actions::NextFinderMatch;
use crate::actions::OpenFinderSelection;
use crate::actions::PrevFinderMatch;
use crate::preview::FinderRefresh;
use crate::widget::FinderMode;
use crate::widget::FinderOpenTarget;
use crate::widget::FinderWidget;
use crate::widget::OpenFinderSelectionArgs;

pub struct FinderPlugin;

impl FinderPlugin {
    pub fn new() -> Self {
        Self
    }

    pub fn open(&mut self, _payload: &(), ctx: &mut PluginExecutionContext) -> PluginResult {
        let mut command = std::process::Command::new("kdc");
        command.arg("--server");
        command.arg(ctx.server_id().to_string());
        command.arg("--origin-window");
        command.arg(ctx.window().origin.window_id.to_string());
        command.arg("--action");
        command.arg("keydo_finder.show");
        command.run_in_pane(ctx, LaunchMode::Float)?;
        Ok(())
    }

    pub fn show(&mut self, _payload: &(), ctx: &mut PluginExecutionContext) -> PluginResult {
        let origin_window_id = ctx.window().origin.window_id;
        let refresh_dispatch = ctx.dispatch().clone();
        let root = ctx.workspace().active_root().clone();
        let finder_widget = FinderWidget::new(
            origin_window_id,
            Vec::new(),
            root,
            refresh_dispatch,
            Arc::clone(ctx.runtime()),
        );

        let widget_handle = ctx.window_ops().set_main_focus::<FinderMode>(finder_widget);
        ctx.window_ops().set_focus(widget_handle)?;
        ctx.window_ops()
            .on::<FinderRefresh>()
            .target_focus(widget_handle)
            .call(FinderWidget::on_refresh);
        Ok(())
    }
}

impl Plugin for FinderPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        // TODO: Figure out a consistent system for having default key bindings and allowing users
        // to disable default key bindings.
        let layer = registrar.keymaps_mut().push_layer(LayerId::new("keydo_finder.defaults"), 10);
        layer
            .bind::<FinderMode>()
            .action_with_payload::<OpenFinderSelection, _>(OpenFinderSelectionArgs {
                target: FinderOpenTarget::Current,
            })
            .keys("Enter");
        layer
            .bind::<FinderMode>()
            .action_with_payload::<OpenFinderSelection, _>(OpenFinderSelectionArgs {
                target: FinderOpenTarget::NewPane,
            })
            .keys("Ctrl+v");
        layer.bind::<FinderMode>().action::<NextFinderMatch>().keys("Down");
        layer.bind::<FinderMode>().action::<PrevFinderMatch>().keys("Up");
        Ok(())
    }
}
