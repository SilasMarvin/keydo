//! Yanking and pasting, through keydo's own register or the system clipboard.

mod paste;
mod provider;
mod register;
mod yank;

use std::sync::OnceLock;
use std::thread;

use keydo_stdx::error::with_causes;
pub use paste::PasteAfter;
pub use paste::PasteBefore;
pub use paste::PastePlacement;
pub use paste::PastePrimaryClipboardAfter;
pub use paste::PastePrimaryClipboardBefore;
pub use paste::PasteSystemClipboardAfter;
pub use paste::PasteSystemClipboardBefore;
pub use paste::ReplaceWithPrimaryClipboard;
pub use paste::ReplaceWithSystemClipboard;
pub use paste::ReplaceWithYankedText;
pub use paste::read_system_clipboard;
pub use provider::ClipboardCache;
pub use provider::ClipboardCommand;
pub use provider::ClipboardProvider;
pub use provider::ClipboardTarget;
pub use provider::CommandProvider;
pub use provider::osc52_sequence;
pub use register::YankRegister;
pub use yank::Yank;
pub use yank::YankToPrimaryClipboard;
pub use yank::YankToSystemClipboard;
pub use yank::write_to_system_clipboard;
pub use yank::yank_into_register;

/// The provider every yank and paste goes through, resolved on first use.
static PROVIDER: OnceLock<ClipboardProvider> = OnceLock::new();

/// Use `provider` instead of detecting one.
///
/// Only takes effect before the first yank or paste, which resolves the provider for the life of
/// the process, and logs a warning otherwise. Call it while building the editor.
pub fn configure_provider(provider: ClipboardProvider) {
    let name = provider.name().into_owned();
    match PROVIDER.set(provider) {
        Ok(()) => tracing::info!(provider = %name, "Configured clipboard provider"),
        Err(_) => tracing::warn!(
            provider = %name,
            "Clipboard provider already resolved; configure_provider had no effect"
        ),
    }
}

/// The provider to use, detecting one if [`configure_provider`] did not name it.
pub(crate) fn provider() -> &'static ClipboardProvider {
    PROVIDER.get_or_init(|| {
        let provider = ClipboardProvider::detect();
        tracing::info!(provider = %provider.name(), "Detected clipboard provider");
        provider
    })
}

/// Run `f` on a named worker thread, logging rather than propagating a spawn failure.
pub(crate) fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(err) = thread::Builder::new().name(name.to_string()).spawn(f) {
        tracing::error!("Could not spawn {name}: {}", with_causes(&err));
    }
}
