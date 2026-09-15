//! What each language server is doing, and what the focused buffer's diagnostics add up to.
//!
//! The loading panel is a widget and the diagnostic counts are a statusline segment; neither
//! gets a handle on the plugin, so server state lives in a process-global behind a lock, the
//! same shape the git plugin uses for its toggles. Diagnostics need no such thing: they are
//! already marks on the buffer, which the context can reach.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::RwLock;

use keydo_core::event::KeydoEvent;
use keydo_core::mark::Mark;
use keydo_core::tui::widget::ViewContext;

use crate::diagnostic::Diagnostic;
use crate::diagnostic::Diagnostics;
use crate::diagnostic::Severity;

/// A server changed state. Carries nothing: the state is in [`shared`], and the point of the
/// event is to reach the main loop, which redraws whatever a frame reads.
pub struct ServerStatusChanged;

impl KeydoEvent for ServerStatusChanged {
    type Scope = keydo_core::event::Global;
    type Payload = ();
}

/// One `$/progress` stream in flight — indexing, fetching metadata, building.
///
/// The report's `message` is deliberately not kept: rust-analyzer's is a full path to the
/// proc-macro shared object it is loading, which is both unbounded and useless to read. The
/// title says what is happening and the percentage says how far along.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Activity {
    pub title: String,
    pub percentage: Option<u32>,
}

/// Where a server is in its lifecycle. Ordered worst-first so folding several servers with
/// `min` surfaces the one the user most needs to know about.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    Failed(String),
    /// Spawned; the handshake has not come back yet.
    Starting,
    /// Answering, but not yet able to answer well: still indexing, fetching metadata or
    /// building. `activity` is whatever it is reporting right now, if anything.
    ///
    /// The handshake is not the end of this. rust-analyzer replies to `initialize` in about a
    /// tenth of a second and then spends a minute becoming useful, so a client that calls that
    /// ready says ready through the whole window where nothing works.
    Loading {
        activity: Option<Activity>,
    },
    Ready,
}

impl State {
    /// Whether the server is up but still getting there — what the loading indicator shows.
    pub fn is_loading(&self) -> bool {
        matches!(self, Self::Starting | Self::Loading { .. })
    }
}

/// Identifies one language server: the process, the connection to it, and what it is doing are
/// all named by this. The root is half of it because a name is not unique when two projects are
/// open at once, and because it is derived from the file rather than the editor's own root.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ServerKey {
    pub name: String,
    pub root: PathBuf,
}

#[derive(Default)]
pub struct Shared {
    servers: RwLock<HashMap<ServerKey, State>>,
}

impl Shared {
    pub fn set(&self, key: ServerKey, state: State) {
        self.servers.write().expect("not poisoned").insert(key, state);
    }

    pub fn state_of(&self, key: &ServerKey) -> Option<State> {
        self.servers.read().expect("not poisoned").get(key).cloned()
    }

    /// Whether this server still has a session. It is dropped from the map when its own ends,
    /// which is the only word the editor gets that a server has gone.
    pub fn is_running(&self, key: &ServerKey) -> bool {
        self.servers.read().expect("not poisoned").contains_key(key)
    }

    pub fn remove(&self, key: &ServerKey) {
        self.servers.write().expect("not poisoned").remove(key);
    }

    /// Every server's state, worst-first, deduplicated by name: two roots running the same
    /// server are one line to the reader, reported at whichever state is worse.
    pub fn worst_by_name(&self) -> Vec<(String, State)> {
        let servers = self.servers.read().expect("not poisoned");
        let mut worst: HashMap<&str, &State> = HashMap::new();
        for (key, state) in servers.iter() {
            worst
                .entry(key.name.as_str())
                .and_modify(|current| {
                    if state < *current {
                        *current = state;
                    }
                })
                .or_insert(state);
        }
        let mut folded: Vec<(String, State)> =
            worst.into_iter().map(|(name, state)| (name.to_string(), state.clone())).collect();
        folded.sort();
        folded
    }
}

/// The process-global server states. The plugin is a singleton, and the loading panel has no
/// other way to reach it.
pub fn shared() -> &'static Arc<Shared> {
    static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();
    SHARED.get_or_init(|| Arc::new(Shared::default()))
}

/// How many diagnostics of each severity the focused buffer holds.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub errors: usize,
    pub warnings: usize,
    pub infos: usize,
    pub hints: usize,
}

impl Counts {
    pub fn is_empty(&self) -> bool {
        self.errors + self.warnings + self.infos + self.hints == 0
    }
}

/// The focused buffer's diagnostic counts.
pub fn counts_for(ctx: &ViewContext<'_>) -> Counts {
    let Some(buffer_id) = ctx.window().active_buffer_id() else {
        return Counts::default();
    };
    let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
        return Counts::default();
    };
    let buffer = buffer_arc.read();
    let Some(tree) = buffer.marks.get::<Diagnostics>() else {
        return Counts::default();
    };

    counts_of(tree.iter().filter_map(|mark| Some((mark, tree.payload(mark.id)?))))
}

/// Adds up the severities of the diagnostics the buffer is actually showing.
///
/// An invalid mark is one whose text has been deleted — `Diagnostics` hides those rather than
/// letting them collapse onto whatever is now adjacent — and the tree still yields them. The
/// squiggles and the gutter signs both skip them, so counting one here is a statusline
/// reporting errors nothing on screen can show.
fn counts_of<'a>(diagnostics: impl Iterator<Item = (Mark, &'a Diagnostic)>) -> Counts {
    let mut counts = Counts::default();
    for (mark, diagnostic) in diagnostics {
        if !mark.is_valid() {
            continue;
        }
        match diagnostic.severity {
            Severity::Error => counts.errors += 1,
            Severity::Warning => counts.warnings += 1,
            Severity::Information => counts.infos += 1,
            Severity::Hint => counts.hints += 1,
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use keydo_core::buffer::core::Buffer;
    use keydo_core::mark::MarkFlags;
    use keydo_stdx::range::Range;
    use ropey::Rope;

    use super::*;
    use crate::diagnostic::Provider;

    fn key(name: &str, root: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from(root) }
    }

    fn busy(title: &str, percentage: Option<u32>) -> State {
        State::Loading { activity: Some(Activity { title: title.into(), percentage }) }
    }

    /// The handshake coming back is not readiness, and the indicator keys off this.
    #[test]
    fn a_server_that_is_up_but_still_indexing_is_not_ready() {
        assert!(State::Starting.is_loading());
        assert!(State::Loading { activity: None }.is_loading());
        assert!(busy("Indexing", Some(42)).is_loading());
        assert!(!State::Ready.is_loading());
        assert!(!State::Failed("no manifest".into()).is_loading());
    }

    #[test]
    fn the_worse_state_wins_when_one_server_runs_for_two_roots() {
        let shared = Shared::default();
        shared.set(key("rust-analyzer", "/a"), State::Ready);
        shared.set(key("rust-analyzer", "/b"), busy("Indexing", Some(10)));

        let folded = shared.worst_by_name();
        assert_eq!(folded.len(), 1, "one name, one line");
        assert_eq!(folded[0].1, busy("Indexing", Some(10)), "busy is worse than ready");
    }

    #[test]
    fn failure_outranks_every_other_state() {
        let shared = Shared::default();
        shared.set(key("rust-analyzer", "/a"), State::Ready);
        shared.set(key("rust-analyzer", "/b"), State::Failed("no manifest".into()));
        assert!(matches!(shared.worst_by_name()[0].1, State::Failed(_)));
    }

    #[test]
    fn several_servers_each_get_a_line() {
        let shared = Shared::default();
        shared.set(key("rust-analyzer", "/a"), State::Ready);
        shared.set(key("gopls", "/b"), State::Starting);

        let folded = shared.worst_by_name();
        assert_eq!(folded.len(), 2);
        assert_eq!(folded[0].0, "gopls", "sorted by name");
    }

    #[test]
    fn a_removed_server_stops_being_reported() {
        let shared = Shared::default();
        shared.set(key("rust-analyzer", "/a"), State::Ready);
        shared.remove(&key("rust-analyzer", "/a"));
        assert!(shared.worst_by_name().is_empty());
    }

    #[test]
    fn counts_report_emptiness() {
        assert!(!Counts { errors: 2, warnings: 1, infos: 0, hints: 3 }.is_empty());
        assert!(Counts::default().is_empty());
    }

    /// Deleting the text a diagnostic describes hides its squiggle and its gutter sign. A
    /// count that still includes it leaves the statusline reporting an error the user has
    /// already removed and cannot see anywhere.
    #[test]
    fn a_diagnostic_whose_text_was_deleted_is_not_counted() {
        let mut buffer =
            Buffer::builder().from_rope("test", Rope::from_str("one\n")).build().expect("buffer");
        let tree = buffer.marks.get_mut::<Diagnostics>();
        tree.insert(
            Range { start: 0, end: 3 },
            Diagnostic {
                severity: Severity::Error,
                message: "boom".into(),
                provider: Provider::pushed_by("rust-analyzer"),
                origin: None,
            },
        );
        let live = tree.iter().next().expect("the mark that was just inserted");
        let diagnostic = tree.payload(live.id).expect("its payload");
        let deleted = Mark { flags: MarkFlags::INVALID, ..live };

        assert_eq!(counts_of([(live, diagnostic)].into_iter()).errors, 1);
        assert_eq!(counts_of([(deleted, diagnostic)].into_iter()).errors, 0);
    }
}
