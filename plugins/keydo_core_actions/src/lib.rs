mod buffers;
mod refresh;
mod save;
mod windows;

pub use buffers::FilePosition;
pub use buffers::OpenFile;
pub use buffers::OpenFileArgs;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
pub use refresh::RefreshAll;
pub use refresh::RefreshBuffer;
pub use save::SaveAll;
pub use save::SaveBuffer;
pub use windows::CloseWindow;
pub use windows::CloseWindowArgs;

pub struct CoreActionsPlugin;

impl CoreActionsPlugin {
    pub fn new() -> Self {
        Self
    }
}

impl Plugin for CoreActionsPlugin {
    fn setup(&mut self, _registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        Ok(())
    }
}
