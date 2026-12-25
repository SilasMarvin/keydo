//! The config and the runtime built for it, shared by everything that reads them while keydo
//! runs. Nothing stores either: a handler or frame reads one [`ConfigSnapshot`], and anything that
//! reads later holds a [`LiveConfig`] and loads it each time.

use std::sync::Arc;

use arc_swap::ArcSwap;

use crate::config::GlobalConfig;
use crate::runtime::GlobalRuntime;

/// The config and the runtime built for it, as one change left them.
#[non_exhaustive]
pub struct ConfigSnapshot {
    pub config: Arc<GlobalConfig>,
    pub runtime: Arc<GlobalRuntime>,
    /// How many changes came before this one, so state derived from an earlier one can tell.
    pub revision: u64,
}

/// The current [`ConfigSnapshot`]; whatever holds a clone reads every change through it.
#[derive(Clone)]
pub struct LiveConfig(Arc<ArcSwap<ConfigSnapshot>>);

/// The one way to change a [`LiveConfig`], held by the engine alone.
pub(crate) struct LiveConfigWriter {
    live: LiveConfig,
    revision: u64,
}

impl LiveConfig {
    pub(crate) fn new(
        config: Arc<GlobalConfig>,
        runtime: Arc<GlobalRuntime>,
    ) -> (Self, LiveConfigWriter) {
        let snapshot = ConfigSnapshot { config, runtime, revision: 0 };
        let live = Self(Arc::new(ArcSwap::from_pointee(snapshot)));
        (live.clone(), LiveConfigWriter { live, revision: 0 })
    }

    pub fn load(&self) -> Arc<ConfigSnapshot> {
        self.0.load_full()
    }
}

impl LiveConfigWriter {
    /// Makes `config` and `runtime` current together.
    pub(crate) fn store(&mut self, config: Arc<GlobalConfig>, runtime: Arc<GlobalRuntime>) {
        self.revision += 1;
        let snapshot = ConfigSnapshot { config, runtime, revision: self.revision };
        self.live.0.store(Arc::new(snapshot));
    }
}

#[cfg(test)]
mod tests;
