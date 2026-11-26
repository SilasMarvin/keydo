//! Typed handles addressing a widget in a window's store.
//!
//! A handle is an id plus a phantom widget type. The type is what lets
//! `WindowContext::with_focus` and the `WindowView` reads hand back a `&W`
//! without the caller downcasting; the id is the whole of the identity.
//!
//! Do not replace the impls below with a derive. A derive bounds each impl on
//! `T`, which the `PhantomData` then requires; widgets are not `Copy`, `Eq` or
//! `Hash`, so the handles would silently stop being any of those.

use std::any::TypeId;
use std::hash::Hash;
use std::hash::Hasher;
use std::marker::PhantomData;

use crate::mode::ModeId;
use crate::tui::widget::Focusable;
use crate::tui::widget::Renderable;
use crate::tui::widget::WidgetId;
use crate::window::FocusId;

pub struct RenderHandle<T: Renderable> {
    id: WidgetId,
    _marker: PhantomData<T>,
}

impl<T: Renderable> RenderHandle<T> {
    pub fn new(id: WidgetId) -> Self {
        Self { id, _marker: PhantomData }
    }

    pub fn id(&self) -> WidgetId {
        self.id
    }

    pub fn widget_type_id(&self) -> TypeId {
        TypeId::of::<T>()
    }
}

impl<T: Renderable> Clone for RenderHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Renderable> Copy for RenderHandle<T> {}

impl<T: Renderable> std::fmt::Debug for RenderHandle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("RenderHandle").field(&self.id).finish()
    }
}

impl<T: Renderable> PartialEq for RenderHandle<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T: Renderable> Eq for RenderHandle<T> {}

impl<T: Renderable> Hash for RenderHandle<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

pub struct FocusHandle<T: Focusable> {
    id: FocusId,
    _marker: PhantomData<T>,
}

impl<T: Focusable> FocusHandle<T> {
    pub(crate) fn new(id: FocusId) -> Self {
        Self { id, _marker: PhantomData }
    }

    pub fn id(&self) -> FocusId {
        self.id
    }

    pub fn widget_type_id(&self) -> TypeId {
        TypeId::of::<T>()
    }
}

impl<T: Focusable> Clone for FocusHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Focusable> Copy for FocusHandle<T> {}

impl<T: Focusable> std::fmt::Debug for FocusHandle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("FocusHandle").field(&self.id).finish()
    }
}

impl<T: Focusable> PartialEq for FocusHandle<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T: Focusable> Eq for FocusHandle<T> {}

impl<T: Focusable> Hash for FocusHandle<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

/// A floating widget attached to another, which a render-only widget can be attached to in turn
/// with [`WindowContext::attach_floating_render_only_to`].
///
/// [`WindowContext::attach_floating_render_only_to`]: crate::window::WindowContext::attach_floating_render_only_to
pub struct AttachedFloat<T: Focusable> {
    pub handle: FocusHandle<T>,
    pub(crate) mode: ModeId,
}

impl<T: Focusable> Clone for AttachedFloat<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Focusable> Copy for AttachedFloat<T> {}
