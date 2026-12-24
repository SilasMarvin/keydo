//! A picker over every action the focused widget can run, searched by id, title and help, that
//! runs the one chosen with the arguments typed after it.
mod actions;
mod plugin;
mod ranking;
mod widget;

pub use actions::OpenCommandPalette;
pub use actions::ShowCommandPalette;
pub use plugin::CommandPalettePlugin;
