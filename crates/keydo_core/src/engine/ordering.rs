//! The order the loop handles what it is sent: what code on the loop sends goes before the next
//! queued message, each action with everything it leads to before the next.

use std::collections::VecDeque;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use parking_lot::Mutex;
use tokio::sync::mpsc;

use crate::dispatch::DispatchMessage;
use crate::dispatch::DispatchSink;
use crate::engine::EngineMsg;

tokio::task_local! {
    /// The loop whose task this is, so what code on it dispatches is handled before the input.
    pub(super) static ON_LOOP: LoopId;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LoopId(u64);

impl LoopId {
    pub(super) fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// A message the loop sent, and how many sends it is from a queued message.
pub(super) struct Sent {
    pub(super) depth: usize,
    pub(super) message: DispatchMessage,
}

/// What the loop is to handle next of what it sent.
pub(super) enum Next {
    Sent(Sent),
    /// The next is this many sends deep, at or past the depth to give way at.
    TooDeep(usize),
    Nothing,
}

/// What the loop sent and has not handled.
#[derive(Default)]
pub(super) struct Unhandled {
    /// How many sends from a queued message the message being handled is.
    depth: usize,
    /// Oldest first, and all of them before any action.
    pub(super) events: VecDeque<Sent>,
    /// Front first, each with everything it leads to before the one behind it.
    actions: VecDeque<Sent>,
    /// Sent since an action was last taken, and due ahead of `actions`, oldest first.
    newest_actions: Vec<Sent>,
}

impl Unhandled {
    fn send(&mut self, message: DispatchMessage) {
        let sent = Sent { depth: self.depth + 1, message };
        match sent.message {
            DispatchMessage::Event(_)
            | DispatchMessage::Redraw
            | DispatchMessage::Later(_)
            | DispatchMessage::OnLoop(_)
            | DispatchMessage::Request(_) => {
                self.events.push_back(sent);
            }
            DispatchMessage::Action { .. }
            | DispatchMessage::ClientAction { .. }
            | DispatchMessage::Configure(_) => self.newest_actions.push(sent),
        }
    }

    fn next(&mut self, give_way_at: usize) -> Next {
        let queue = if self.events.is_empty() {
            self.queue_newest_actions();
            &mut self.actions
        } else {
            &mut self.events
        };
        match queue.front() {
            None => Next::Nothing,
            Some(sent) if sent.depth >= give_way_at => Next::TooDeep(sent.depth),
            Some(_) => queue.pop_front().map_or(Next::Nothing, Next::Sent),
        }
    }

    /// The next action, when events are what it is waiting behind.
    fn starved_action(&mut self) -> Option<Sent> {
        if self.events.is_empty() {
            return None;
        }
        self.queue_newest_actions();
        self.actions.pop_front()
    }

    fn queue_newest_actions(&mut self) {
        for sent in self.newest_actions.drain(..).rev() {
            self.actions.push_front(sent);
        }
    }

    fn is_empty(&self) -> bool {
        self.events.is_empty() && self.actions.is_empty() && self.newest_actions.is_empty()
    }
}

pub(super) struct RunnerDispatchSink {
    pub(super) tx: mpsc::UnboundedSender<EngineMsg>,
    pub(super) loop_id: LoopId,
    /// What the runner's own task sent, handled before the next queued message.
    pub(super) unhandled: Mutex<Unhandled>,
}

impl RunnerDispatchSink {
    pub(super) fn new(tx: mpsc::UnboundedSender<EngineMsg>) -> Self {
        Self { tx, loop_id: LoopId::next(), unhandled: Mutex::default() }
    }

    /// Notes how deep the message about to be handled is, for what handling it sends.
    pub(super) fn handling(&self, depth: usize) {
        self.unhandled.lock().depth = depth;
    }

    pub(super) fn next(&self, give_way_at: usize) -> Next {
        self.unhandled.lock().next(give_way_at)
    }

    pub(super) fn starved_action(&self) -> Option<Sent> {
        self.unhandled.lock().starved_action()
    }

    pub(super) fn has_unhandled(&self) -> bool {
        !self.unhandled.lock().is_empty()
    }
}

impl DispatchSink for RunnerDispatchSink {
    fn dispatch(&self, message: DispatchMessage) {
        if ON_LOOP.try_with(|loop_id| *loop_id == self.loop_id).unwrap_or(false) {
            self.unhandled.lock().send(message);
        } else if self.tx.send(EngineMsg::Dispatch { message }).is_err() {
            tracing::debug!("Discarded a background message after the engine stopped");
        }
    }
}
