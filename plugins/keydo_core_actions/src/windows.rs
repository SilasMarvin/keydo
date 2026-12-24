use clap::Parser;
use keydo_core::action::Action;
use keydo_core::action::ClapParams;
use keydo_core::action::PluginTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::dispatch::ClientAction;
use keydo_core::register_action;
use keydo_core::window::WindowId;
use serde::Deserialize;
use serde::Serialize;

use crate::CoreActionsPlugin;

#[derive(Debug, Parser, Serialize, Deserialize, Default)]
pub struct CloseWindowArgs {
    pub window_id: Option<WindowId>,
}

pub struct CloseWindow;

impl Action for CloseWindow {
    const ID: &'static str = "keydo_core_actions.close_window";
    const TITLE: &'static str = "Close Window";
    const DESCRIPTION: &'static str = "Close a window, the current one unless another is given.";
    const CATEGORY: &'static str = "Window";
    type Params = ClapParams<CloseWindowArgs>;
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(CloseWindow, close_window);

fn close_window(
    _: &mut CoreActionsPlugin,
    params: &ClapParams<CloseWindowArgs>,
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    let window_id = params.window_id.unwrap_or(ctx.window_id());
    ctx.dispatch()
        .dispatch_client_action_in(window_id, ClientAction::CloseWindow { id: window_id });
    Ok(())
}
