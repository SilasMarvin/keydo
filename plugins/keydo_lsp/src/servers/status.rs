//! What each language server is doing.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::RwLock;

use keydo_core::event::KeydoEvent;

/// A server changed state: started, finished loading, failed, or ended. Handlers forget servers
/// that have gone, announce the buffers a newly ready one should hear about, and redraw.
pub struct ServerStatusChanged;

impl KeydoEvent for ServerStatusChanged {
    type Payload = ();
}

/// One `$/progress` stream in flight.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Activity {
    pub title: String,
    pub percentage: Option<u32>,
}

/// Where a server is in its lifecycle. Ordered worst-first, so `min` picks the worst.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    Failed(String),
    /// Spawned; the handshake has not come back yet.
    Starting,
    /// Answering, but not yet able to answer well.
    Loading {
        activity: Option<Activity>,
    },
    Ready,
}

impl State {
    /// Whether the server is up but still getting there.
    pub fn is_loading(&self) -> bool {
        matches!(self, Self::Starting | Self::Loading { .. })
    }
}

/// Identifies one language server: its name and the root it was started for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ServerKey {
    pub name: String,
    pub root: PathBuf,
}

/// Which session an entry belongs to; two sessions can overlap under one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SessionId(pub u64);

#[derive(Default, Debug)]
pub struct ServerStates {
    servers: RwLock<HashMap<ServerKey, (SessionId, State)>>,
}

impl ServerStates {
    /// Records `state`, unless a later session already speaks for `key`.
    pub fn set(&self, key: ServerKey, session: SessionId, state: State) {
        let mut servers = self.servers.write().expect("not poisoned");
        // A session that has been replaced must not report over the one that replaced it:
        // `remove` is already guarded this way, and a late report here would outlive it.
        if servers.get(&key).is_some_and(|(held, _)| *held > session) {
            return;
        }
        servers.insert(key, (session, state));
    }

    pub fn state_of(&self, key: &ServerKey) -> Option<State> {
        self.servers.read().expect("not poisoned").get(key).map(|(_, state)| state.clone())
    }

    /// Whether this server still has a session.
    pub fn is_running(&self, key: &ServerKey) -> bool {
        self.servers.read().expect("not poisoned").contains_key(key)
    }

    /// Forgets `key`, but only while it still names `session`.
    pub fn remove(&self, key: &ServerKey, session: SessionId) {
        let mut servers = self.servers.write().expect("not poisoned");
        if servers.get(key).is_some_and(|(held, _)| *held == session) {
            servers.remove(key);
        }
    }

    /// Every server's state, worst-first, deduplicated by name.
    pub fn worst_by_name(&self) -> Vec<(String, State)> {
        let servers = self.servers.read().expect("not poisoned");
        let mut worst: HashMap<&str, &State> = HashMap::new();
        for (key, (_, state)) in servers.iter() {
            let held = worst.entry(key.name.as_str()).or_insert(state);
            if state < *held {
                *held = state;
            }
        }
        let mut folded: Vec<(String, State)> =
            worst.into_iter().map(|(name, state)| (name.to_string(), state.clone())).collect();
        folded.sort();
        folded
    }
}

/// The process-global server states.
pub fn server_states() -> &'static Arc<ServerStates> {
    static STATES: OnceLock<Arc<ServerStates>> = OnceLock::new();
    STATES.get_or_init(|| Arc::new(ServerStates::default()))
}

#[cfg(test)]
mod tests {

    use super::*;

    fn key(name: &str, root: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from(root) }
    }

    fn busy(title: &str, percentage: Option<u32>) -> State {
        State::Loading { activity: Some(Activity { title: title.into(), percentage }) }
    }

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
        let shared = ServerStates::default();
        shared.set(key("rust-analyzer", "/a"), SessionId(1), State::Ready);
        shared.set(key("rust-analyzer", "/b"), SessionId(1), busy("Indexing", Some(10)));

        let folded = shared.worst_by_name();
        assert_eq!(folded.len(), 1, "one name, one line");
        assert_eq!(folded[0].1, busy("Indexing", Some(10)), "busy is worse than ready");
    }

    #[test]
    fn failure_outranks_every_other_state() {
        let shared = ServerStates::default();
        shared.set(key("rust-analyzer", "/a"), SessionId(1), State::Ready);
        shared.set(key("rust-analyzer", "/b"), SessionId(1), State::Failed("no manifest".into()));
        assert!(matches!(shared.worst_by_name()[0].1, State::Failed(_)));
    }

    #[test]
    fn several_servers_each_get_a_line() {
        let shared = ServerStates::default();
        shared.set(key("rust-analyzer", "/a"), SessionId(1), State::Ready);
        shared.set(key("gopls", "/b"), SessionId(1), State::Starting);

        let folded = shared.worst_by_name();
        assert_eq!(folded.len(), 2);
        assert_eq!(folded[0].0, "gopls", "sorted by name");
    }

    #[test]
    fn a_removed_server_stops_being_reported() {
        let shared = ServerStates::default();
        shared.set(key("rust-analyzer", "/a"), SessionId(1), State::Ready);
        shared.remove(&key("rust-analyzer", "/a"), SessionId(1));
        assert!(shared.worst_by_name().is_empty());
    }

    #[test]
    fn a_replaced_session_takes_nothing_with_it_when_it_ends() {
        let shared = ServerStates::default();
        let key = key("rust-analyzer", "/w");

        shared.set(key.clone(), SessionId(1), State::Ready);
        shared.set(key.clone(), SessionId(2), State::Starting);
        shared.remove(&key, SessionId(1));

        assert_eq!(shared.state_of(&key), Some(State::Starting), "the new session is untouched");

        shared.remove(&key, SessionId(2));
        assert!(!shared.is_running(&key), "its own session ending does clear it");
    }
}
