//! While a key sequence is unfinished, shows the keys that can come next and what each does.

use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::tui::popup::NOTIFICATION_Z;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::RenderOnly;
use keydo_core::tui::widget::Renderable;
use keydo_core::window::WindowOpened;

mod menu;
#[cfg(test)]
mod tests;

use menu::Menu;

/// Over every other float but notifications: it is up only while a key is waited for.
const MENU_Z: u8 = NOTIFICATION_Z - 1;

/// Shows the menu in every mode it was not told to hide in.
#[derive(Default)]
pub struct WhichKeyPlugin {
    hidden_in: Vec<ModeId>,
}

impl WhichKeyPlugin {
    /// Shows no menu in `M`. For a mode where text is typed and a sequence starts with a letter,
    /// such as `j k` to leave insert mode: the menu would open at every `j`.
    pub fn hide_in<M: Mode>(mut self) -> Self {
        self.hidden_in.push(ModeId::of::<M>());
        self
    }

    fn on_window_opened(&mut self, _: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        let widget = WhichKeyWidget { hidden_in: self.hidden_in.clone() };
        ctx.add_floating_render_only(widget, MENU_Z);
        Ok(())
    }
}

impl Plugin for WhichKeyPlugin {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.on::<WindowOpened>().call(Self::on_window_opened);
        Ok(())
    }
}

struct WhichKeyWidget {
    hidden_in: Vec<ModeId>,
}

impl WhichKeyWidget {
    fn menu(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Menu> {
        if self.hidden_in.contains(&ctx.focused_widget().mode()) {
            return None;
        }
        Some(Menu::new(&ctx.key_continuations()?, ctx.actions()))
    }
}

impl Renderable for WhichKeyWidget {
    type Mount = RenderOnly;

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        if let Some(menu) = self.menu(ctx) {
            menu.render(area, buf, ctx.runtime().theme());
        }
    }
}

impl Floatable for WhichKeyWidget {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        self.menu(ctx)?.place(ctx.main_area(), ctx.cursor())
    }
}
