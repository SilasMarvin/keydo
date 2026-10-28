//! A picker over the open buffers that opens, saves and closes them.
mod actions;
mod plugin;
mod widget;

pub use actions::CancelBufferList;
pub use actions::CloseBufferListSelection;
pub use actions::NextBufferListMatch;
pub use actions::OpenBufferList;
pub use actions::OpenBufferListSelection;
pub use actions::PrevBufferListMatch;
pub use actions::SaveBufferListSelection;
pub use actions::ShowBufferList;
pub use plugin::BufferListPlugin;
pub use widget::BufferListOpenTarget;
pub use widget::CloseBufferListSelectionArgs;
pub use widget::OpenBufferListSelectionArgs;
