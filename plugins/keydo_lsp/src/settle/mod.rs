//! When to ask the questions that should wait for the typing to stop.

use std::time::Duration;

use keydo_core::context::Global;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::Event;
use tokio::task::JoinHandle;

// Longer than the gap between keystrokes, short enough that the answers feel immediate.
const SETTLE_AFTER: Duration = Duration::from_millis(250);

/// The editing has stopped. The payload is the generation this was armed at.
pub struct Settled;

impl Event for Settled {
    type Payload = u64;
    type Scope = Global;
}

/// Times [`Settled`], once per burst of editing.
#[derive(Default, Debug)]
pub struct Settling {
    generation: u64,
    waiting: Option<JoinHandle<()>>,
}

impl Settling {
    /// Restarts the wait, cancelling the one it supersedes.
    pub fn arm(&mut self, dispatch: &DispatchBus) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            // Unreachable from the editor, which runs its loop on a runtime.
            tracing::error!("no runtime to time the settle on; nothing will be asked");
            return;
        };
        if let Some(waiting) = self.waiting.take() {
            waiting.abort();
        }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let dispatch = dispatch.clone();
        self.waiting = Some(handle.spawn(async move {
            tokio::time::sleep(SETTLE_AFTER).await;
            dispatch.dispatch_event::<Settled>(generation);
        }));
    }

    /// Whether `generation` is the wait still outstanding.
    pub fn is_current(&self, generation: u64) -> bool {
        self.generation == generation
    }
}

#[cfg(test)]
mod tests;
