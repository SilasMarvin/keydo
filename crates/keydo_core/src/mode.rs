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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeScope {
    Global,
    WidgetScoped,
}

pub trait Mode: Send + Sync + 'static {
    const ID: &'static str;
    const SCOPE: ModeScope;
}

pub trait GlobalMode: Mode {}
pub trait ScopedMode: Mode {}

#[derive(Debug, Clone)]
pub struct ModeDefinition {
    pub id: ModeId,
    pub title: Option<crate::Tendril>,
    pub description: Option<crate::Tendril>,
    pub scope: ModeScope,
}

impl ModeDefinition {
    pub fn global(id: &'static str) -> Self {
        Self { id: ModeId::new(id), title: None, description: None, scope: ModeScope::Global }
    }

    pub fn widget_scoped(id: &'static str) -> Self {
        Self { id: ModeId::new(id), title: None, description: None, scope: ModeScope::WidgetScoped }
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

#[derive(Debug, Clone)]
pub struct ModeStack {
    default_global_mode: ModeId,
    stack: Vec<ActiveMode>,
}

impl ModeStack {
    pub fn new(default_global_mode: ModeId) -> Self {
        Self { default_global_mode, stack: Vec::new() }
    }

    pub fn current(&mut self) -> &ActiveMode {
        if self.stack.is_empty() {
            self.stack.push(ActiveMode {
                id: self.default_global_mode.clone(),
                scope: ActiveModeScope::Global,
            });
        }

        self.stack.last().expect("just ensured non-empty")
    }

    pub fn current_id(&mut self) -> &ModeId {
        &self.current().id
    }

    pub fn push_global(&mut self, id: ModeId) {
        self.stack.push(ActiveMode { id, scope: ActiveModeScope::Global });
    }

    pub fn push_widget_scoped(&mut self, id: ModeId, widget_id: WidgetId) {
        self.stack.push(ActiveMode { id, scope: ActiveModeScope::WidgetScoped { widget_id } });
    }

    pub fn push_global_typed<M: GlobalMode>(&mut self) {
        self.push_global(ModeId::new(M::ID));
    }

    pub fn push_widget_scoped_typed<M: ScopedMode>(&mut self, widget_id: WidgetId) {
        self.push_widget_scoped(ModeId::new(M::ID), widget_id);
    }

    pub fn pop(&mut self) -> Option<ActiveMode> {
        self.stack.pop()
    }
}

pub struct CoreNormal;

impl Mode for CoreNormal {
    const ID: &'static str = "core.normal";
    const SCOPE: ModeScope = ModeScope::Global;
}

impl GlobalMode for CoreNormal {}
