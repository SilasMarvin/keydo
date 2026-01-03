mod actions;
mod plugin;
mod preview;
mod widget;

pub const FINDER_MODE: &str = "keydo_finder.finder";

pub use actions::NextFinderMatch;
pub use actions::OpenFinder;
pub use actions::OpenFinderSelection;
pub use actions::PrevFinderMatch;
pub use actions::ShowFinder;
pub use plugin::FinderPlugin;
