//! Lean beyond what any language server gives: the goals at the cursor, which lines the server
//! is still checking, and restarting a file whose imports changed.
//!
//! All of it comes from the server named [`LEAN`](keydo_lsp::config::LEAN), through `keydo_lsp`.

pub mod goal;
pub mod progress;
pub mod restart;

use std::collections::HashMap;
use std::collections::HashSet;

use keydo_core::buffer::events::BufferEdited;
use keydo_core::buffer::events::BufferRetargeted;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::CtxScope;
use keydo_core::context::Global;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::tui::widget::editor::events::SelectionChanged;
use keydo_core::window::WindowClosed;
use keydo_core::window::handle::Handle;
use keydo_lsp::LspPlugin;
use keydo_lsp::extension::ServerAnswered;
use keydo_lsp::extension::ServerNotified;
use keydo_lsp::extension::ServerStarted;
use keydo_lsp::extension::ServerStopped;
use keydo_lsp::extension::Stopped;
use keydo_types::BufferId;
use keydo_types::WindowId;

use crate::goal::At;
use crate::goal::GoalPanel;
use crate::progress::Processing;
use crate::progress::ProgressGutter;

pub struct LeanPlugin {
    /// The server's name in its definition.
    server: String,
    /// The language whose buffers this plugin serves.
    language: String,
    /// The columns the goal panel takes.
    goal_width: u16,
    /// Each window's goal panel, while it shows a Lean file.
    panels: HashMap<WindowId, Handle<GoalPanel>>,
    /// Whether the goal panel is put away in every window, until switched back on.
    hidden: bool,
    /// Windows a cursor has moved in, which showing the panel again reaches.
    windows: HashSet<WindowId>,
    /// Where each window last asked for goals.
    asked: HashMap<WindowId, At>,
}

impl LeanPlugin {
    pub fn new() -> Self {
        Self {
            server: "lean".into(),
            language: "lean".into(),
            goal_width: 50,
            panels: HashMap::new(),
            hidden: false,
            windows: HashSet::new(),
            asked: HashMap::new(),
        }
    }

    /// Asks the server defined as `name`.
    pub fn server(mut self, name: impl Into<String>) -> Self {
        self.server = name.into();
        self
    }

    /// Gives the goal panel `columns` columns.
    pub fn goal_width(mut self, columns: u16) -> Self {
        self.goal_width = columns;
        self
    }

    /// Whether the goal panel opens by itself in a window showing a Lean file; when `false`, it
    /// stays put away until [`ToggleLeanGoals`](crate::goal::ToggleLeanGoals) shows it.
    pub fn auto_open(mut self, open: bool) -> Self {
        self.hidden = !open;
        self
    }

    fn on_window_closed(&mut self, window_id: &WindowId) {
        self.panels.remove(window_id);
        self.windows.remove(window_id);
        self.asked.remove(window_id);
    }

    fn on_server_stopped(
        &mut self,
        stopped: &Stopped,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        if stopped.server == self.server {
            self.clear_progress(stopped, ctx);
            self.forget_goals(stopped, ctx);
        }
        Ok(())
    }

    /// Whether `buffer_id` is a Lean file.
    fn is_lean<S: CtxScope>(&self, buffer_id: BufferId, ctx: Ctx<'_, S>) -> bool {
        ctx.buffers().get(buffer_id).is_some_and(|buffer| {
            let buffer = buffer.read();
            buffer.language().is_some_and(|language| language.config.name() == self.language)
        })
    }
}

impl Default for LeanPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for LeanPlugin {
    type Requires = (LspPlugin,);

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.on::<SelectionChanged>().call(Self::on_selection_changed);
        registrar.on::<BufferEdited>().call(|lean, edit, ctx| {
            lean.ask_again(edit.buffer_id, Some(&edit.changes), ctx);
            Ok(())
        });
        registrar.on::<BufferRetargeted>().call(|lean, moved, ctx| {
            if let Some(buffer) = ctx.buffers().get(moved.buffer_id) {
                buffer.write().marks_mut().drop_namespace::<Processing>();
            }
            lean.refresh_goals(Some(moved.buffer_id), ctx)
        });
        registrar.on::<ServerStopped>().call(Self::on_server_stopped);
        registrar.on::<ServerStarted>().call(Self::on_server_started);
        registrar.on::<ServerAnswered>().call(Self::on_server_answered);
        registrar.on::<ServerNotified>().call(Self::on_server_notified);
        registrar.on::<WindowClosed>().call(|lean, window_id, _| {
            lean.on_window_closed(window_id);
            Ok(())
        });
        registrar.register_gutter("lean.progress", ProgressGutter);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
