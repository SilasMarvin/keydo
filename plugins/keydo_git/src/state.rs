//! Plugin state. Two scopes:
//! - [`GitState`] / [`DiffJob`] live in each **buffer**'s extension bag (shared across splits of
//!   one file).
//! - [`GitShared`] is process-global (the plugin is a singleton): the two global visibility toggles
//!   (inline diff overlay, blame gutter). The decoration provider, the gutter renderers, and action
//!   handlers all read it through [`shared`] — action handlers get no `&mut Plugin`, so a shared
//!   handle is the only way they can reach this state.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;

use crate::diff::DiffHunk;
use crate::repo::BlameLineInfo;

/// Per-buffer git state, cached in the buffer's extension bag.
#[derive(Default)]
pub struct GitState {
    pub path: PathBuf,
    pub branch: Option<String>,
    /// Whether the working tree has uncommitted changes (repo-level; cached per buffer).
    pub dirty: bool,
    pub hunks: Vec<DiffHunk>,
    /// Per-line blame (against HEAD), indexed by 0-based line; `Some` only on the first
    /// line of each commit run. Empty until blame is toggled on and resolved.
    pub blame: Vec<Option<BlameLineInfo>>,
}

/// Per-buffer diff coalescing: collapses a burst of edits into at most one running diff.
#[derive(Default)]
pub struct DiffJob {
    /// A worker is currently computing this buffer's diff.
    pub in_flight: bool,
    /// The buffer changed mid-flight; recompute when the worker returns.
    pub dirty: bool,
}

/// Per-buffer blame coalescing — blame traverses history, so never run two at once.
#[derive(Default)]
pub struct BlameJob {
    pub in_flight: bool,
    pub dirty: bool,
}

/// Process-global git state behind interior mutability. The diff base is deliberately *not*
/// here: the always-on working surface is pinned to the index (see `request_diff`), and each
/// picker carries its own review base per invocation — there is no shared, mutable base.
pub struct GitShared {
    /// Whether the inline-diff overlay is shown (global toggle; off by default).
    pub inline_visible: AtomicBool,
    /// Whether the blame gutter is shown (global toggle; off by default).
    pub blame_visible: AtomicBool,
}

impl GitShared {
    fn new() -> Self {
        Self { inline_visible: AtomicBool::new(false), blame_visible: AtomicBool::new(false) }
    }
}

static SHARED: OnceLock<Arc<GitShared>> = OnceLock::new();

/// The singleton shared state, created on first use. Cheap to call repeatedly (an
/// `OnceLock` load plus an `Arc` clone).
pub fn shared() -> Arc<GitShared> {
    Arc::clone(SHARED.get_or_init(|| Arc::new(GitShared::new())))
}
