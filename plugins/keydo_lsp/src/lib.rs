//! Language server support.
//!
//! Server results that describe positions are stored as marks, so they follow the text as it
//! is edited. Results that arrive for a document version the buffer has already moved past
//! are dropped and re-requested rather than mapped forward.

mod config;
mod jsonrpc;
mod server;
mod transport;

use keydo_core::buffer::BufferId;
use keydo_core::buffer::events::OpenedBuffer;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;

use crate::config::Config;
use crate::server::Servers;

#[derive(Default)]
pub struct LspPlugin {
    config: Config,
    servers: Servers,
}

impl LspPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    fn on_buffer_opened(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let Some(buffer) = ctx.buffers().get(*buffer_id) else {
            return Ok(());
        };
        let language = buffer.read().language.as_ref().map(|state| state.config.name.clone());
        let Some(language) = language else {
            return Ok(());
        };

        let root = ctx.workspace().active_root().clone();
        for (name, server) in self.config.servers_for(&language) {
            match self.servers.ensure_started(name, server, &root) {
                Ok(true) => tracing::info!(server = name, language, "starting language server"),
                Ok(false) => {}
                Err(err) => tracing::error!(server = name, "could not start: {err}"),
            }
        }
        Ok(())
    }
}

impl Plugin for LspPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        self.config = Config::load()?;
        registrar.on::<OpenedBuffer>().call(Self::on_buffer_opened);
        Ok(())
    }
}
