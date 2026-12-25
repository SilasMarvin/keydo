//! A picker over the open buffers that opens, saves and closes them.
mod actions;
mod plugin;
mod widget;

pub use actions::CancelBufferList;
pub use actions::CloseSelectedBuffer;
pub use actions::NextBufferItem;
pub use actions::OpenBufferList;
pub use actions::OpenSelectedBuffer;
pub use actions::PrevBufferItem;
pub use actions::SaveSelectedBuffer;
pub use actions::ShowBufferList;
pub use plugin::BufferListPlugin;
pub use widget::CloseBufferListSelectionArgs;
