//! Plugin state. Two scopes:
//! - [`GitState`] / [`DiffJob`] live in each **buffer**'s extension bag (shared across splits of
//!   one file).
//! - [`GitShared`] is the plugin's: the two global visibility switches (inline diff overlay, blame
//!   gutter). The plugin owns it and its render providers hold clones, since they never see the
//!   plugin.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use keydo_core::action::Switch;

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
    /// line of each commit run. Empty until blame is turned on and resolved.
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

/// The plugin's switches, behind interior mutability for the providers that read them. The diff
/// base is deliberately *not* here: the always-on working surface is pinned to the index (see
/// `request_diff`), and each picker carries its own review base per invocation — there is no
/// shared, mutable base.
#[derive(Default)]
pub struct GitShared {
    /// Whether the inline-diff overlay is shown (global; off by default).
    pub inline_visible: AtomicBool,
    /// Whether the blame gutter is shown (global; off by default).
    pub blame_visible: AtomicBool,
}

/// Applies `switch` to `flag`, returning the new value if that changed it.
pub fn switch_flag(flag: &AtomicBool, switch: Switch) -> Option<bool> {
    let mut on = flag.load(Ordering::Relaxed);
    let changed = switch.apply(&mut on);
    flag.store(on, Ordering::Relaxed);
    changed.then_some(on)
}
