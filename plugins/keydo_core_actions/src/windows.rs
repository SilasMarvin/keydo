use clap::Parser;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::register_action;
use keydo_core::server::ServerAction;
use keydo_core::window::WindowId;
use keydo_core::window::WindowOps;
use serde::Deserialize;
use serde::Serialize;

use crate::CoreActionsPlugin;

#[derive(Debug, Parser, Serialize, Deserialize, Default)]
pub struct CloseWindowArgs {
    pub window_id: Option<WindowId>,
}

pub struct CloseWindow;

impl KeydoAction for CloseWindow {
    const ID: &'static str = "keydo_core_actions.close_window";
    const TITLE: &'static str = "Close Window";
    const DESCRIPTION: &'static str = "Close a window. Defaults to the current";
    const CATEGORY: &'static str = "Core";
    type Params = ParsedActionParams<CloseWindowArgs>;
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(CloseWindow, close_window);

fn close_window(
    params: &ParsedActionParams<CloseWindowArgs>,
    ctx: &mut PluginExecutionContext,
) -> PluginActionResult {
    let window_id = params.params.window_id.unwrap_or(ctx.window().id());
    ctx.dispatch().dispatch_server_action(ServerAction::CloseWindow { id: window_id });
    Ok(PluginActionOutcome::Done)
}
