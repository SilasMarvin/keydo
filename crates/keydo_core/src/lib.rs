pub mod buffer;
pub mod chars;
pub mod event;
pub mod graphemes;
pub mod history;
pub mod line_ending;
pub mod movement;
pub mod plugin;
pub mod selection;
pub mod settings;
pub mod term;
pub mod test;
pub mod transaction;
pub mod tui;
pub mod window;

pub type Tendril = smartstring::SmartString<smartstring::LazyCompact>;
