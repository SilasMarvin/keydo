//! Typed handles naming a widget in a window.
//!
//! A handle is an id plus a phantom widget type. The type is what lets a context hand back a `&W`
//! without the caller downcasting; the id is the whole of the identity. Only core makes one.
//!
//! The impls are by hand: a derive would bound them on `W`, which widgets do not satisfy.

use std::any::TypeId;
use std::hash::Hash;
use std::hash::Hasher;
use std::marker::PhantomData;

use crate::mode::ModeId;
use crate::tui::widget::Focusable;
use crate::tui::widget::Renderable;
use crate::tui::widget::WidgetId;
use crate::window::FocusId;

/// A widget of type `W`, from when its mount is queued; `None` to read until the mount lands, and
/// for good if it is refused or the widget is removed.
pub struct Handle<W> {
    id: WidgetId,
    _widget: PhantomData<fn() -> W>,
}

impl<W: Renderable> Handle<W> {
    pub(crate) fn new(id: WidgetId) -> Self {
        Self { id, _widget: PhantomData }
    }

    pub fn id(self) -> WidgetId {
        self.id
    }
}

impl<W> Clone for Handle<W> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<W> Copy for Handle<W> {}

impl<W> PartialEq for Handle<W> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<W> Eq for Handle<W> {}

impl<W> Hash for Handle<W> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl<W> std::fmt::Debug for Handle<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Handle").field(&self.id).finish()
    }
}

impl<W: Renderable> From<Handle<W>> for WidgetId {
    fn from(handle: Handle<W>) -> WidgetId {
        handle.id
    }
}

/// A focus widget's handle with a mode it was in, which attaching to it is bound to.
pub struct ActiveHandle<W: Focusable> {
    pub(crate) handle: Handle<W>,
    pub(crate) mode: ModeId,
}

impl<W: Focusable> ActiveHandle<W> {
    pub(crate) fn new(handle: Handle<W>, mode: ModeId) -> Self {
        Self { handle, mode }
    }

    pub fn handle(self) -> Handle<W> {
        self.handle
    }

    pub fn mode(self) -> ModeId {
        self.mode
    }
}

impl<W: Focusable> Clone for ActiveHandle<W> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<W: Focusable> Copy for ActiveHandle<W> {}

impl<W: Focusable> std::fmt::Debug for ActiveHandle<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActiveHandle")
            .field("handle", &self.handle)
            .field("mode", &self.mode)
            .finish()
    }
}

impl<W: Focusable> PartialEq for ActiveHandle<W> {
    fn eq(&self, other: &Self) -> bool {
        self.handle == other.handle && self.mode == other.mode
    }
}

impl<W: Focusable> Eq for ActiveHandle<W> {}

/// A focus widget as the window holds it. Only core makes one.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ActiveWidget {
    pub(crate) id: FocusId,
    pub(crate) widget_type: TypeId,
    /// The widget type's name, for messages.
    pub(crate) widget_name: &'static str,
    pub(crate) mode: ModeId,
}

impl ActiveWidget {
    pub(crate) fn new(
        id: FocusId,
        widget_type: TypeId,
        widget_name: &'static str,
        mode: ModeId,
    ) -> Self {
        Self { id, widget_type, widget_name, mode }
    }

    pub fn id(&self) -> WidgetId {
        self.id.widget_id()
    }

    pub fn widget_type(&self) -> TypeId {
        self.widget_type
    }

    pub fn mode(&self) -> ModeId {
        self.mode
    }

    pub(crate) fn widget_name(&self) -> &'static str {
        self.widget_name
    }

    /// Its handle, when it is a `W`.
    pub fn typed<W: Focusable>(&self) -> Option<ActiveHandle<W>> {
        (self.widget_type == TypeId::of::<W>())
            .then(|| ActiveHandle::new(Handle::new(self.id.widget_id()), self.mode))
    }
}
