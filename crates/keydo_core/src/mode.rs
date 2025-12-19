use crate::tui::widget::FocusWidget;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModeId(pub &'static str);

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
    type Widget: FocusWidget;
}

#[derive(Debug, Clone)]
pub struct NonEmptyModeStack {
    current: ModeId,
    rest: Vec<ModeId>,
}

impl NonEmptyModeStack {
    pub fn new(initial: ModeId) -> Self {
        Self { current: initial, rest: Vec::new() }
    }

    pub fn current(&self) -> ModeId {
        self.current
    }

    pub fn set(&mut self, mode: ModeId) {
        self.current = mode;
        self.rest.clear();
    }

    pub fn push(&mut self, mode: ModeId) {
        self.rest.push(self.current);
        self.current = mode;
    }

    pub fn pop(&mut self) -> Option<ModeId> {
        let prev = self.rest.pop()?;
        let old = self.current;
        self.current = prev;
        Some(old)
    }
}
