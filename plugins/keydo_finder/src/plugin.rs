use clap::Parser;
use keydo_core::action::ParsedActionParams;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::context::ExecutionContext;
use keydo_core::keymap::LayerId;
use keydo_core::mode::ModeId;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::window::WindowOps;
use serde::Deserialize;
use serde::Serialize;

use crate::FINDER_MODE;
use crate::actions::NextFinderMatch;
use crate::actions::OpenFinderSelection;
use crate::actions::PrevFinderMatch;
use crate::widget::FinderMode;
use crate::widget::FinderOpenTarget;
use crate::widget::FinderWidget;
use crate::widget::OpenFinderSelectionArgs;

#[derive(Debug, Parser, Serialize, Deserialize)]
pub struct ShowFinderArgs {
    #[arg(long)]
    pub parent_window: u64,
}

pub struct FinderPlugin;

impl FinderPlugin {
    pub fn new() -> Self {
        Self
    }

    pub fn open(&mut self, _payload: &(), ctx: &mut PluginExecutionContext) -> PluginResult {
        let mut command = std::process::Command::new("kdc");
        command.arg("run");
        command.arg("--server");
        command.arg(ctx.server_id().to_string());
        command.arg("--action");
        command.arg(format!("keydo_finder.show --parent-window {}", ctx.window().window_id));
        command.run_in_pane(ctx, LaunchMode::Float)?;
        Ok(())
    }

    pub fn show(
        &mut self,
        payload: &ParsedActionParams<ShowFinderArgs>,
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        let parent_window_id = payload.params.parent_window;
        let refresh_dispatch = ctx.dispatch_bus().clone();
        let widget_handle = ctx.window_ops().set_main_focus::<FinderMode>(FinderWidget::new(
            parent_window_id,
            Vec::new(),
            refresh_dispatch,
        ));
        ctx.window_ops().set_focus::<FinderMode>(widget_handle)?;
        ctx.dispatch_bus().request_exit_on_mode_change_from(ModeId::new(FINDER_MODE));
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
