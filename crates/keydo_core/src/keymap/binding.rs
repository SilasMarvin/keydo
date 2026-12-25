//! One binding: its keys and what they run.

use std::any::TypeId;
use std::sync::Arc;

use super::KeyScope;
use super::KeySequence;
use crate::Tendril;
use crate::action::invocation::ActionInvocation;
use crate::action::registry::ActionRegistry;
use crate::context::CtxMut;
use crate::context::InWindow;

/// What a binding that runs code is called when it has no title.
const INLINE_TITLE: &str = "Inline Action";

type InlineActionHandler =
    Arc<dyn for<'c> Fn(&mut CtxMut<'c, InWindow>) -> anyhow::Result<()> + Send + Sync>;

#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Binding {
    pub scope: KeyScope,
    pub sequence: KeySequence,
    /// What this binding is called in place of its action's title.
    pub title: Option<Tendril>,
    pub invocation: BindingInvocation,
}

impl Binding {
    pub(crate) fn new(
        scope: KeyScope,
        sequence: KeySequence,
        invocation: BindingInvocation,
    ) -> Self {
        Self { scope, sequence, title: None, invocation }
    }

    /// What to call this binding: its own title, else its action's.
    pub fn title_in<'a>(&'a self, actions: &'a ActionRegistry) -> &'a str {
        if let Some(title) = &self.title {
            return title;
        }
        match &self.invocation {
            BindingInvocation::Action(invocation) => {
                let id = invocation.action();
                actions.get(&id).map_or(id.as_str(), |action| action.metadata.title.as_str())
            }
            BindingInvocation::Inline(_) => INLINE_TITLE,
        }
    }
}

#[derive(Clone)]
pub enum ParamsSource {
    Unit,
    Static(Arc<dyn std::any::Any + Send + Sync>),
}

impl ParamsSource {
    /// `Unit` for `()`, so every unit-params binding reads the same.
    pub fn static_value<T: Send + Sync + 'static>(value: T) -> Self {
        if TypeId::of::<T>() == TypeId::of::<()>() {
            return Self::Unit;
        }
        Self::Static(Arc::new(value))
    }
}

#[derive(Clone)]
#[non_exhaustive]
pub enum BindingInvocation {
    Action(ActionInvocation),
    Inline(InlineActionHandler),
}

impl std::fmt::Debug for BindingInvocation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Action(invocation) => {
                f.debug_tuple("BindingInvocation::Action").field(invocation).finish()
            }
            Self::Inline(_) => f.write_str("BindingInvocation::Inline(..)"),
        }
    }
}

impl std::fmt::Debug for ParamsSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unit => f.write_str("ParamsSource::Unit"),
            Self::Static(_) => f.write_str("ParamsSource::Static(..)"),
        }
    }
}

impl ParamsSource {
    pub fn evaluate(&self) -> Arc<dyn std::any::Any + Send + Sync> {
        match self {
            Self::Unit => Arc::new(()),
            Self::Static(params) => Arc::clone(params),
        }
    }
}

#[cfg(test)]
mod tests;
