use keydo_core::action::KeydoAction;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::keymap::LayerId;
use keydo_core::mode::Mode;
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
    const DESCRIPTION: &'static str = "Open the finder widget.";
    const CATEGORY: &'static str = "Finder";
    type Params = ();
    type Target = PluginTarget<FinderPlugin>;
}

register_action!(OpenFinder, FinderPlugin::open);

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

#[derive(Default)]
pub struct FinderWidget;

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
    fn accept(
        &mut self,
        widget_id: WidgetId,
        _payload: &(),
        ctx: &mut InputContext<'_>,
    ) -> anyhow::Result<()> {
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
        let widget = ctx.window_ops().add_floating_focus::<FinderMode>(
            FinderWidget::default(),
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

        tracing::error!("opened finder widget {}", widget.id());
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
