pub mod chars;
pub mod graphemes;
pub mod history;
pub mod line_ending;
pub mod movement;
pub mod selection;
pub mod test;
pub mod transaction;

pub type Tendril = smartstring::SmartString<smartstring::LazyCompact>;
