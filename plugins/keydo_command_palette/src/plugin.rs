use std::any::TypeId;

use keydo_core::action::Action as _;
use keydo_core::command::CommandExt;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::multiplexer::LaunchMode;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;

use crate::actions::CancelCommandPalette;
use crate::actions::CommandPaletteMode;
use crate::actions::CompleteSelectedCommand;
use crate::actions::NextCommandItem;
use crate::actions::PrevCommandItem;
use crate::actions::RunSelectedCommand;
use crate::actions::ShowCommandPalette;
use crate::widget::CommandPaletteWidget;

pub struct CommandPalettePlugin;

impl Default for CommandPalettePlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandPalettePlugin {
    pub fn new() -> Self {
        Self
    }

    pub(crate) fn open(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let mut command = std::process::Command::new("kdc");
        command.arg("--action");
        command.arg(ShowCommandPalette::ID);
        command.add_server_arg(ctx.read_only());
        command.add_origin_window_arg(ctx.read_only());
        command.run_in_pane(ctx.read_only(), LaunchMode::Float)?;
        Ok(())
    }

    pub(crate) fn show(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let origin = *ctx.origin();
        let origin_active = origin.active_widget.or(Some(ctx.focused_widget()));
        let attached: Vec<TypeId> = match (origin_active, ctx.window_by_id(origin.window_id)) {
            (Some(host), Some(window)) => window.live_attachment_types(host.id()).collect(),
            _ => Vec::new(),
        };
        let mut widget =
            CommandPaletteWidget::new(ctx.actions(), ctx.keymaps(), origin_active, &attached);
        if let Some(aliases) = ctx.runtime().catalog() {
            widget.add_aliases(aliases);
        }
        let widget_handle = ctx.set_main::<CommandPaletteMode>(widget);
        ctx.set_focus(widget_handle);
        Ok(())
    }
}

impl Plugin for CommandPalettePlugin {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        let layer = registrar.default_keys();
        layer.bind::<CommandPaletteMode>().action::<RunSelectedCommand>().keys("Enter");
        layer.bind::<CommandPaletteMode>().action::<CancelCommandPalette>().keys("Esc");
        layer.bind::<CommandPaletteMode>().action::<CompleteSelectedCommand>().keys("Tab");
        layer.bind::<CommandPaletteMode>().action::<CompleteSelectedCommand>().keys("Shift+Tab");
        layer.bind::<CommandPaletteMode>().action::<NextCommandItem>().keys("Down");
        layer.bind::<CommandPaletteMode>().action::<PrevCommandItem>().keys("Up");

        Ok(())
    }
}
