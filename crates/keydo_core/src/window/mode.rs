use nonempty::NonEmpty;

use crate::tui::widget::Focusable;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModeId(pub &'static str);

impl std::fmt::Display for ModeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl ModeId {
    pub const fn new(id: &'static str) -> Self {
        Self(id)
    }

    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl From<&'static str> for ModeId {
    fn from(value: &'static str) -> Self {
        ModeId::new(value)
    }
}

/// A mode is always tied to a specific widget type.
pub trait Mode: Send + Sync + 'static {
    const ID: &'static str;
    const TITLE: &'static str;
    const DESCRIPTION: &'static str;
    type Widget: Focusable;
}

#[derive(Debug, Clone)]
pub struct ModeStack {
    inner: NonEmpty<ModeId>,
}

impl ModeStack {
    pub fn new(initial: ModeId) -> Self {
        Self { inner: NonEmpty::new(initial) }
    }

    pub fn current(&self) -> ModeId {
        self.inner.head
    }

    pub fn set(&mut self, mode: ModeId) {
        self.inner.head = mode;
        self.inner.tail.clear();
    }

    pub fn push(&mut self, mode: ModeId) {
        self.inner.tail.insert(0, self.inner.head);
        self.inner.head = mode;
    }

    pub fn pop(&mut self) -> Option<ModeId> {
        if self.inner.tail.is_empty() {
            return None;
        }
        let prev = self.inner.tail.remove(0);
        let old = self.inner.head;
        self.inner.head = prev;
        Some(old)
    }
}
