use std::collections::VecDeque;

use crate::action::ActionInvocation;

#[derive(Default)]
pub struct ActionQueue {
    queue: VecDeque<ActionInvocation>,
}

impl ActionQueue {
    pub fn new() -> Self {
        Self { queue: VecDeque::new() }
    }

    pub fn push(&mut self, invocation: ActionInvocation) {
        self.queue.push_back(invocation);
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub fn pop(&mut self) -> Option<ActionInvocation> {
        self.queue.pop_front()
    }

    pub fn extend<I: IntoIterator<Item = ActionInvocation>>(&mut self, iter: I) {
        self.queue.extend(iter);
    }

    pub fn drain(self) -> VecDeque<ActionInvocation> {
        self.queue
    }

    pub fn into_queue(self) -> VecDeque<ActionInvocation> {
        self.queue
    }

    pub fn drain_iter(&mut self) -> impl Iterator<Item = ActionInvocation> + '_ {
        self.queue.drain(..)
    }
}
