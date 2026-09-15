//! When to ask the questions that should wait for the typing to stop.
//!
//! Timed here rather than off an editor-wide quiet signal, which any plugin could starve.

use std::time::Duration;

use keydo_core::dispatch::DispatchBus;
use keydo_core::event::Global;
use keydo_core::event::KeydoEvent;
use tokio::task::JoinHandle;

/// Longer than the gap between keystrokes, short enough that the answers feel immediate.
const SETTLE_AFTER: Duration = Duration::from_millis(250);

/// The editing has stopped. The payload is the generation this was armed at.
pub struct Settled;

impl KeydoEvent for Settled {
    type Scope = Global;
    type Payload = u64;
}

/// Times [`Settled`], once per burst of editing.
#[derive(Default)]
pub struct Settling {
    generation: u64,
    waiting: Option<JoinHandle<()>>,
}

impl Settling {
    /// Restarts the wait, cancelling the one it supersedes.
    ///
    /// Cancelling matters more than the generation does: every global event repaints every
    /// window, so a timer left to fire and be ignored still costs a render per keystroke.
    pub fn arm(&mut self, dispatch: &DispatchBus) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            // Unreachable from the editor, which runs its loop on a runtime. Said out loud
            // because the alternative is a feature that silently stops working.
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
    ///
    /// A cancelled timer that had already sent its event is still on its way here.
    pub fn is_current(&self, generation: u64) -> bool {
        self.generation == generation
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Mutex;

    use keydo_core::dispatch::Audience;
    use keydo_core::dispatch::DispatchMessage;
    use keydo_core::dispatch::DispatchSink;
    use keydo_core::event::Event;

    use super::*;

    #[derive(Default)]
    struct Collector {
        settled: Mutex<Vec<u64>>,
    }

    impl DispatchSink for Collector {
        fn dispatch(&self, _audience: Audience, message: DispatchMessage) {
            if let DispatchMessage::Event(Event { payload, .. }) = message
                && let Some(generation) = payload.downcast_ref::<u64>()
            {
                self.settled.lock().expect("not poisoned").push(*generation);
            }
        }
    }

    fn bus() -> (DispatchBus, Arc<Collector>) {
        let collector = Arc::new(Collector::default());
        (DispatchBus::new(collector.clone()), collector)
    }

    #[tokio::test(start_paused = true)]
    async fn the_wait_fires_once_the_typing_stops() {
        let (dispatch, collected) = bus();
        let mut settling = Settling::default();

        settling.arm(&dispatch);
        tokio::time::sleep(SETTLE_AFTER * 2).await;

        let settled = collected.settled.lock().expect("not poisoned").clone();
        assert_eq!(settled, [1]);
        assert!(settling.is_current(1));
    }

    /// The point of arming: a burst of edits is one question, not one per keystroke.
    #[tokio::test(start_paused = true)]
    async fn arming_again_cancels_the_wait_it_supersedes() {
        let (dispatch, collected) = bus();
        let mut settling = Settling::default();

        for _ in 0..5 {
            settling.arm(&dispatch);
            tokio::time::sleep(SETTLE_AFTER / 5).await;
        }
        tokio::time::sleep(SETTLE_AFTER * 2).await;

        let settled = collected.settled.lock().expect("not poisoned").clone();
        assert_eq!(settled, [5], "only the last wait survives to be asked");
    }

    #[tokio::test(start_paused = true)]
    async fn a_superseded_generation_is_not_the_current_one() {
        let (dispatch, _) = bus();
        let mut settling = Settling::default();

        settling.arm(&dispatch);
        settling.arm(&dispatch);

        assert!(!settling.is_current(1), "the first wait was superseded");
        assert!(settling.is_current(2));
    }
}
