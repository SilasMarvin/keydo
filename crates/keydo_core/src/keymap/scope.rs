//! Where a binding is live.

use std::any::TypeId;

use crate::attachment::Attachment;
use crate::mode::ModeId;

/// Which bindings are live together: a widget type's in one of its modes, or an attachment type's.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyScope {
    Mode { widget_type: TypeId, mode: ModeId },
    Attachment { attachment_type: TypeId, title: &'static str },
}

impl KeyScope {
    pub fn title(&self) -> &'static str {
        match self {
            Self::Mode { mode, .. } => mode.title(),
            Self::Attachment { title, .. } => title,
        }
    }
}

/// What `bind::<Self>()` binds in: a mode, through `register_mode!`, or an [`Attachment`].
pub trait BindingScope: ScopeOf {}

/// The scope behind a [`BindingScope`]; implemented by `register_mode!` and for attachments.
#[doc(hidden)]
pub trait ScopeOf: 'static {
    fn key_scope() -> KeyScope;
}

impl<A: Attachment> BindingScope for A {}

impl<A: Attachment> ScopeOf for A {
    fn key_scope() -> KeyScope {
        KeyScope::Attachment { attachment_type: TypeId::of::<A>(), title: A::TITLE }
    }
}
