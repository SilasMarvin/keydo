use std::any::TypeId;

use ahash::AHashMap;

use crate::tui::widget::KeydoWidget;
use crate::tui::widget::WidgetId;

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
    type Widget: KeydoWidget;
    const TITLE: Option<&'static str> = None;
    const DESCRIPTION: Option<&'static str> = None;
}

#[derive(Debug, Clone)]
pub struct ModeInstance {
    pub id: ModeId,
    pub widget_id: WidgetId,
    pub widget_type: TypeId,
}

#[derive(Debug, Default)]
pub struct ModeStacks {
    stacks: AHashMap<WidgetId, Vec<ModeInstance>>,
}

impl ModeStacks {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn current_for_widget(&self, widget_id: WidgetId) -> Option<&ModeInstance> {
        self.stacks.get(&widget_id).and_then(|s| s.last())
    }

    pub fn set_mode(
        &mut self,
        widget_id: WidgetId,
        widget_type: TypeId,
        mode: ModeId,
    ) -> anyhow::Result<()> {
        let entry = self.stacks.entry(widget_id).or_default();
        entry.clear();
        entry.push(ModeInstance { id: mode, widget_id, widget_type });
        Ok(())
    }

    pub fn push<M: Mode>(
        &mut self,
        widget_id: WidgetId,
        actual_widget_type: TypeId,
    ) -> anyhow::Result<()> {
        let expected = TypeId::of::<M::Widget>();
        if expected != actual_widget_type {
            anyhow::bail!(
                "Attempted to push mode {} for wrong widget type: expected {:?}, got {:?}",
                M::ID,
                expected,
                actual_widget_type
            );
        }

        let entry = self.stacks.entry(widget_id).or_default();
        entry.push(ModeInstance {
            id: ModeId::new(M::ID),
            widget_id,
            widget_type: actual_widget_type,
        });
        Ok(())
    }

    pub fn pop(&mut self, widget_id: WidgetId) -> Option<ModeInstance> {
        let stack = self.stacks.get_mut(&widget_id)?;
        let popped = stack.pop();
        if stack.is_empty() {
            self.stacks.remove(&widget_id);
        }
        popped
    }

    pub fn remove_widget(&mut self, widget_id: WidgetId) {
        self.stacks.remove(&widget_id);
    }
}
