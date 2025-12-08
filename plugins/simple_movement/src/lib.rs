use keydo::context::PluginContext;
use keydo::plugin::{Plugin, PluginRegistrar};
use keydo_core::buffer::OpenedBuffer;

pub struct SimpleMovementPlugin {}

impl SimpleMovementPlugin {
    pub fn new() -> Self {
        Self {}
    }

    pub fn on_opened_buffer(&mut self, buffer_id: &u64) {
        tracing::error!("[Stateful] Opened buffer: {buffer_id}");
    }

    pub fn on_opened_buffer_with_context(&mut self, buffer_id: &u64, ctx: &mut PluginContext) {
        tracing::error!(
            "[Stateful w/ Context] Opened buffer: {buffer_id}. Window size is {}x{}",
            ctx.window.width,
            ctx.window.height
        );
    }
}

impl Plugin for SimpleMovementPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<Self>) {
        // 1. Stateful listener (method)
        registrar.on::<OpenedBuffer>().call(Self::on_opened_buffer);

        // 2. Stateless listener (closure)
        registrar.on::<OpenedBuffer>().call(|buffer_id: &u64| {
            tracing::error!("[Stateless] Opened buffer: {buffer_id}");
        });

        // 3. Stateful listener with context
        registrar.on::<OpenedBuffer>().call(Self::on_opened_buffer_with_context);
    }
}
