//! Where the language-server panels stack.

/// Lowest first: what the user asked for covers what came unasked.
pub(crate) const LOADING_Z: u8 = 240;
pub(crate) const SIGNATURE_Z: u8 = 244;
pub(crate) const HOVER_Z: u8 = 245;
pub(crate) const COMPLETION_Z: u8 = 246;
pub(crate) const COMPLETION_DOCS_Z: u8 = 247;
