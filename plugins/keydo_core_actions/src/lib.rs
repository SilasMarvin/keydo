//! The editing actions most editors bind: undo and redo, saving, opening files, moving between
//! buffers, closing windows, comments, formatting and reloading buffers from disk, with the
//! indentation actions in [`indent`] and the live settings in [`settings`].
//!
//! Add [`CoreActionsPlugin`] with `add_plugin(CoreActionsPlugin::new())`. The bundled movement
//! plugins require it and give many of its actions keys or aliases. It binds only `Enter` and
//! `Esc` in the prompt [`SaveAs`] opens. Bind an action your movement leaves unbound, such as
//! [`FormatBuffer`], in your own layer.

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
pub use buffers::GotoBuffer;
pub use buffers::GotoBufferArgs;
pub use buffers::NewScratchBuffer;
pub use buffers::OpenFile;
pub use buffers::OpenFileArgs;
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
pub use refresh::RefreshAllBuffers;
pub use refresh::RefreshBuffer;
pub use save::SaveAllBuffers;
pub use save::SaveAndCloseWindow;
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
