//! What each language server is doing.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::RwLock;

use keydo_core::context::Global;
use keydo_core::event::Event;

/// A server changed state: started, finished loading, failed, or ended. Handlers forget servers
/// that have gone, announce the buffers a newly ready one should hear about, and redraw.
pub struct ServerStatusChanged;

impl Event for ServerStatusChanged {
    type Payload = ();
    type Scope = Global;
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
        // Ordered by name as it is built, so there is no sort to leave out.
        let mut worst: BTreeMap<&str, &State> = BTreeMap::new();
        for (key, (_, state)) in servers.iter() {
            let held = worst.entry(key.name.as_str()).or_insert(state);
            if state < *held {
                *held = state;
            }
        }
        worst.into_iter().map(|(name, state)| (name.to_string(), state.clone())).collect()
    }
}

/// The process-global server states.
pub fn server_states() -> &'static Arc<ServerStates> {
    static STATES: OnceLock<Arc<ServerStates>> = OnceLock::new();
    STATES.get_or_init(|| Arc::new(ServerStates::default()))
}

#[cfg(test)]
mod tests;
