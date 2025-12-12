use crossterm::event::Event;
use keydo_core::buffer::OpenedBuffer;
use keydo_core::plugin::context::PluginContext;
use keydo_core::plugin::{Plugin, PluginRegistrar, PluginResult};
use keydo_core::term::TerminalEvent;

pub struct SimpleMovementPlugin {}

impl SimpleMovementPlugin {
    pub fn new() -> Self {
        Self {}
    }

    pub fn on_terminal_event(&mut self, event: &Event) -> PluginResult {
        tracing::error!("TERM EVENT: {:?}", event);
        Ok(())
    }

    pub fn on_opened_buffer(&mut self, buffer_id: &u64) -> PluginResult {
        tracing::error!("[Stateful] Opened buffer: {buffer_id}");
        Ok(())
    }

    pub fn on_opened_buffer_with_context(
        &mut self,
        buffer_id: &u64,
        ctx: &mut PluginContext,
    ) -> PluginResult {
        tracing::error!(
            "[Stateful w/ Context] Opened buffer: {buffer_id}. Window size is {}x{}",
            ctx.window.width,
            ctx.window.height
        );
        Ok(())
    }
}

impl Plugin for SimpleMovementPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<Self>) -> PluginResult {
        // 1. Stateful listener (method)
        registrar.on::<OpenedBuffer>().call(Self::on_opened_buffer);

        // 2. Stateless listener (closure)
        registrar.on::<OpenedBuffer>().call(|buffer_id: &u64| {
            tracing::error!("[Stateless] Opened buffer: {buffer_id}");
            Ok(())
        });

        // 3. Stateful listener with context
        registrar.on::<OpenedBuffer>().call(Self::on_opened_buffer_with_context);

        registrar.on::<TerminalEvent>().call(Self::on_terminal_event);

        Ok(())
    }
}
