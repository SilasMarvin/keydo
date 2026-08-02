//! System clipboard integration.

mod paste;
mod provider;
mod yank;

use std::sync::OnceLock;
use std::thread;

use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
pub use paste::PasteFromClipboard;
pub use paste::PasteFromPrimary;
pub use provider::ClipboardCache;
pub use provider::ClipboardCommand;
pub use provider::ClipboardProvider;
pub use provider::ClipboardTarget;
pub use provider::CommandProvider;
pub use provider::osc52_sequence;
pub use yank::YankToClipboard;
pub use yank::YankToPrimary;

/// The clipboard's contents, delivered in response to a paste request.
#[derive(Debug, Clone)]
pub struct ClipboardContents {
    pub target: ClipboardTarget,
    pub text: String,
}

/// Emitted on the requesting window once a clipboard read resolves.
pub struct ClipboardRead;

impl KeydoEvent for ClipboardRead {
    type Payload = ClipboardContents;
}

/// The configured provider override, or `None` to detect one.
static CONFIGURED: OnceLock<Option<ClipboardProvider>> = OnceLock::new();

/// The resolved provider, detected on first use.
static PROVIDER: OnceLock<ClipboardProvider> = OnceLock::new();

/// The provider to use, detecting one if the config did not name it.
pub(crate) fn provider() -> &'static ClipboardProvider {
    PROVIDER.get_or_init(|| {
        let provider =
            CONFIGURED.get().cloned().flatten().unwrap_or_else(ClipboardProvider::detect);
        tracing::info!(provider = %provider.name(), "Selected clipboard provider");
        provider
    })
}

/// Run `f` on a named worker thread, logging rather than propagating a spawn failure.
pub(crate) fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(err) = thread::Builder::new().name(name.to_string()).spawn(f) {
        tracing::error!("Failed to spawn {name}: {err}");
    }
}

#[derive(Default)]
pub struct ClipboardPlugin {
    provider: Option<ClipboardProvider>,
}

impl ClipboardPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// Use `provider` instead of detecting one.
    pub fn provider(mut self, provider: ClipboardProvider) -> Self {
        self.provider = Some(provider);
        self
    }

    fn on_clipboard_read(
        contents: &ClipboardContents,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        ctx.globals()
            .write()
            .get_or_default::<ClipboardCache>()
            .set(contents.target, contents.text.clone());
        paste::apply(contents, ctx);
        Ok(())
    }
}

impl Plugin for ClipboardPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        let _ = CONFIGURED.set(self.provider.clone());
        registrar.on::<ClipboardRead>().call(Self::on_clipboard_read);
        Ok(())
    }
}
