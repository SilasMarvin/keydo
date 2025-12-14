use crate::Tendril;
use crate::tui::widget::WidgetId;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModeId(Tendril);

impl ModeId {
    pub fn new(id: impl Into<Tendril>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeScope {
    Global,
    WidgetScoped,
}

#[derive(Debug, Clone)]
pub struct ModeDefinition {
    pub id: ModeId,
    pub title: Option<Tendril>,
    pub description: Option<Tendril>,
    pub scope: ModeScope,
}

impl ModeDefinition {
    pub fn global(id: impl Into<Tendril>) -> Self {
        Self {
            id: ModeId::new(id),
            title: None,
            description: None,
            scope: ModeScope::Global,
        }
    }

    pub fn widget_scoped(id: impl Into<Tendril>) -> Self {
        Self {
            id: ModeId::new(id),
            title: None,
            description: None,
            scope: ModeScope::WidgetScoped,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveModeScope {
    Global,
    WidgetScoped { widget_id: WidgetId },
}

#[derive(Debug, Clone)]
pub struct ActiveMode {
    pub id: ModeId,
    pub scope: ActiveModeScope,
}

#[derive(Debug, Default, Clone)]
pub struct ModeStack {
    stack: Vec<ActiveMode>,
}

impl ModeStack {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn current(&self) -> Option<&ActiveMode> {
        self.stack.last()
    }

    pub fn push_global(&mut self, id: ModeId) {
        self.stack.push(ActiveMode { id, scope: ActiveModeScope::Global });
    }

    pub fn push_widget_scoped(&mut self, id: ModeId, widget_id: WidgetId) {
        self.stack.push(ActiveMode { id, scope: ActiveModeScope::WidgetScoped { widget_id } });
    }

    pub fn pop(&mut self) -> Option<ActiveMode> {
        self.stack.pop()
    }
}
