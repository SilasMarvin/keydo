//! Where a picker's Enter-like actions open what is selected.

use clap::Parser;
use clap::ValueEnum;
use serde::Deserialize;
use serde::Serialize;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
pub enum OpenTarget {
    /// The window the picker was opened from.
    #[default]
    Current,
    NewPane,
}

/// The params of an action that opens a picker's selected item.
#[derive(Debug, Default, Parser, Serialize, Deserialize)]
pub struct OpenSelectionArgs {
    /// Where to open it.
    #[arg(value_enum, default_value_t)]
    pub target: OpenTarget,
}

#[cfg(test)]
mod tests;
