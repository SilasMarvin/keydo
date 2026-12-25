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
mod tests {
    use super::*;

    #[test]
    fn the_target_is_a_word_that_may_be_left_out() {
        let target = |args: &[&str]| {
            let args = ["open_selected"].iter().chain(args);
            OpenSelectionArgs::try_parse_from(args).map(|args| args.target).ok()
        };
        assert_eq!(target(&[]), Some(OpenTarget::Current));
        assert_eq!(target(&["current"]), Some(OpenTarget::Current));
        assert_eq!(target(&["new-pane"]), Some(OpenTarget::NewPane));
        assert_eq!(target(&["elsewhere"]), None);
    }
}
