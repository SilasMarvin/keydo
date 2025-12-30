use clap::Parser;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::context::ExecutionContext;
use keydo_core::keymap::LayerId;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::register_action;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::FocusRenderContext;
use keydo_core::tui::widget::FocusWidget;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::WidgetId;
use keydo_core::window::WindowOps;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Widget;
use serde::Deserialize;
use serde::Serialize;

const FINDER_MODE: &str = "keydo_finder.finder";

pub struct FinderMode;

impl Mode for FinderMode {
    const ID: &'static str = FINDER_MODE;
    const TITLE: &'static str = "Finder";
    const DESCRIPTION: &'static str = "Modal context for the finder widget.";
    type Widget = FinderWidget;
}

pub struct OpenFinder;

impl KeydoAction for OpenFinder {
    const ID: &'static str = "keydo_finder.open";
    const TITLE: &'static str = "Open Finder";
    const DESCRIPTION: &'static str = "Open the finder widget in a floating client.";
    const CATEGORY: &'static str = "Finder";
    type Params = ();
    type Target = PluginTarget<FinderPlugin>;
}

register_action!(OpenFinder, FinderPlugin::open);

pub struct ShowFinder;

#[derive(Debug, Parser, Serialize, Deserialize)]
pub struct ShowFinderArgs {
    #[arg(long)]
    parent_window: u64,
}

impl KeydoAction for ShowFinder {
    const ID: &'static str = "keydo_finder.show";
    const TITLE: &'static str = "Show Finder";
    const DESCRIPTION: &'static str = "Show the finder widget in the current window.";
    const CATEGORY: &'static str = "Finder";
    type Params = ParsedActionParams<ShowFinderArgs>;
    type Target = PluginTarget<FinderPlugin>;
}

register_action!(ShowFinder, FinderPlugin::show);

pub struct AcceptFinder;

impl KeydoAction for AcceptFinder {
    const ID: &'static str = "keydo_finder.accept";
    const TITLE: &'static str = "Accept Finder";
    const DESCRIPTION: &'static str = "Accept the current finder selection and close.";
    const CATEGORY: &'static str = "Finder";
    type Params = ();
    type Target = WidgetTarget<FinderWidget>;
}

register_widget_action_in!(AcceptFinder, FinderMode, FinderWidget::accept);

pub struct FinderWidget {
    parent_window_id: u64,
}

impl FocusWidget for FinderWidget {
    fn render(&mut self, area: Rect, buf: &mut Buffer, _ctx: &FocusRenderContext) {
        Paragraph::new("Finder (stub) — press Enter to close").render(area, buf);
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl FinderWidget {
    fn new(parent_window_id: u64) -> Self {
        Self { parent_window_id }
    }

    fn accept(
        &mut self,
        widget_id: WidgetId,
        _payload: &(),
        ctx: &mut InputContext<'_>,
    ) -> anyhow::Result<()> {
        tracing::info!(
            "Finder accepted in window {}; selection handling not implemented yet",
            self.parent_window_id
        );
        ctx.window_ops().remove_widget(widget_id);
        Ok(())
    }
}

pub struct FinderPlugin;

impl FinderPlugin {
    pub fn new() -> Self {
        Self
    }

    fn open(&mut self, _payload: &(), ctx: &mut PluginExecutionContext) -> PluginResult {
        let mut command = std::process::Command::new("kdc");
        command.arg("run");
        command.arg("--server");
        command.arg(ctx.server_id().to_string());
        command.arg("--action");
        command.arg(format!("keydo_finder.show --parent-window {}", ctx.window().window_id));
        command.run_in_pane(ctx, LaunchMode::Float)?;
        Ok(())
    }

    fn show(
        &mut self,
        payload: &ParsedActionParams<ShowFinderArgs>,
        ctx: &mut PluginExecutionContext,
    ) -> PluginResult {
        let parent_window_id = payload.params.parent_window;
        let widget = ctx.window_ops().add_floating_focus::<FinderMode>(
            FinderWidget::new(parent_window_id),
            50,
            Box::new(|area| {
                let width = area.width.saturating_mul(3) / 4;
                let height = 3;
                let x = area.x + (area.width.saturating_sub(width)) / 2;
                let y = area.y + (area.height.saturating_sub(height)) / 3;
                Rect { x, y, width, height }
            }),
        );

        ctx.window_ops().set_focus::<FinderMode>(widget)?;
        ctx.dispatch_bus().request_exit_on_mode_change_from(ModeId::new(FINDER_MODE));

        Ok(())
    }
}

impl Plugin for FinderPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        // TODO: Figure out a consisten system for having default key bindings and allowing users
        // to disable default key bindings.
        let layer = registrar.keymaps_mut().push_layer(LayerId::new("keydo_finder.defaults"), 10);
        layer.bind::<FinderMode>().action::<AcceptFinder>().keys("Enter");

        Ok(())
    }
}
