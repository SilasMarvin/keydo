use keydo::plugin::{Plugin, PluginRegistrar};
use keydo_core::buffer::OpenedBuffer;

pub struct SimpleMovementPlugin {}

impl SimpleMovementPlugin {
    pub fn new() -> Self {
        Self {}
    }

    pub fn on_opened_buffer(&mut self, buffer_id: &u64) {
        tracing::error!("OPENED -- CALLED ON SELF: {buffer_id}");
    }
}

impl Plugin for SimpleMovementPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<Self>) {
        // // 1. Add stateful listener (method)
        registrar.on::<OpenedBuffer>().call(Self::on_opened_buffer);

        // 2. Add stateless listener (closure)
        registrar.on::<OpenedBuffer>().call(|buffer_id: &u64| {
            tracing::error!("OPENED: {buffer_id}");
        });
    }
}
