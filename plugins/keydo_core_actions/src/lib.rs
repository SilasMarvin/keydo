mod buffers;
mod comment;
mod format;
mod goto;
pub mod indent;
mod redo;
mod refresh;
mod save;
pub mod settings;
mod undo;
mod windows;

pub use buffers::FilePosition;
pub use buffers::NewScratchBuffer;
pub use buffers::OpenFile;
pub use buffers::OpenFileArgs;
pub use buffers::ShowBuffer;
pub use buffers::ShowBufferArgs;
pub use buffers::listed_buffers;
pub use comment::ToggleBlockComments;
pub use comment::ToggleComments;
pub use comment::ToggleLineComments;
pub use format::FormatBuffer;
pub use goto::GotoFile;
pub use goto::GotoLastAccessedBuffer;
pub use goto::GotoLastEditedBuffer;
pub use goto::GotoNextBuffer;
pub use goto::GotoPrevBuffer;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;
pub use redo::Redo;
pub use refresh::RefreshAll;
pub use refresh::RefreshBuffer;
pub use save::SaveAll;
pub use save::SaveAndClose;
pub use save::SaveAs;
pub use save::SaveAsArgs;
pub use save::SaveBuffer;
pub use save::SaveBufferArgs;
pub use undo::Undo;
pub use windows::CloseWindow;
pub use windows::CloseWindowArgs;

pub struct CoreActionsPlugin;

impl Default for CoreActionsPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreActionsPlugin {
    pub fn new() -> Self {
        Self
    }
}

impl Plugin for CoreActionsPlugin {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        save::bind(registrar);
        Ok(())
    }
}
