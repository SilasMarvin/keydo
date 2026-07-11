//! Git pickers (floating clients) and their shared diff preview.

pub mod changed_files;
pub mod hunks;
pub mod preview;

use clap::Parser;
use serde::Deserialize;
use serde::Serialize;

/// The `base` parameter carried by every comparison action (changed-files, hunks). The
/// base rides the action itself — there is no global "set base" mode — and defaults to
/// `head` (working-tree vs `HEAD`). Accepts `head`, `index`, `branch:<name>`, `rev:<ref>`,
/// or a bare ref. See [`crate::diff::DiffBase::parse`].
#[derive(Debug, Clone, Parser, Serialize, Deserialize)]
pub struct BaseArgs {
    #[arg(default_value = "head")]
    pub base: String,
}

impl Default for BaseArgs {
    fn default() -> Self {
        Self { base: "head".to_string() }
    }
}
