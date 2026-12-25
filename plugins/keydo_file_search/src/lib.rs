//! A picker over the project's files by name, with a preview of the selected file.
//!
//! Add [`FileSearchPlugin`] with `add_plugin(FileSearchPlugin::new())`, along with
//! `keydo_core_actions::CoreActionsPlugin`, and bind [`OpenFileSearch`]. It opens the picker in a
//! floating pane of the terminal multiplexer, listing the files under the window's project root
//! that are not hidden or ignored by `.gitignore` and the other standard ignore files.

mod actions;
mod plugin;
mod widget;

pub use actions::CancelFileSearch;
pub use actions::NextFileItem;
pub use actions::OpenFileSearch;
pub use actions::OpenSelectedFile;
pub use actions::PrevFileItem;
pub use actions::ShowFileSearch;
pub use plugin::FileSearchPlugin;
