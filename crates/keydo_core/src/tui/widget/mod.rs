use std::any::Any;
use std::any::TypeId;

use cursor::Cursor;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::context::Ctx;
use crate::context::CtxMut;
use crate::context::Of;
use crate::context::Taken;
use crate::context::Target;
use crate::keymap::KeyChord;
use crate::mode::Mode;
use crate::mode::ModeId;
use crate::mode::ModeStack;
use crate::term::TerminalInput;

pub mod cursor;
pub mod document;
pub mod editor;
pub(crate) mod erased;
pub mod input_line;

use erased::Erased;
use erased::ErasedFloat;
use erased::ErasedFloatFocus;
use erased::ErasedFocus;
use erased::Typed;

/// Names a mounted widget. Only core makes one, as it mounts the widget.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WidgetId(u64);

impl WidgetId {
    pub(crate) fn fresh() -> Self {
        Self(rand::random())
    }

    /// An id no window has mounted, for tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn unmounted(raw: u64) -> Self {
        Self(raw)
    }
}

impl std::fmt::Display for WidgetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// An action's verdict after being handed one claimed key: whether to keep
/// claiming the keystream or release it. Returned by a [`KeyClaim`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Flow {
    /// Hand me the next key too — the interaction is not finished.
    Continue,
    /// The interaction is done; release the keystream back to the keymap.
    Done,
}

/// A handler that has claimed the keystream: it is handed each subsequent key
/// synchronously (before the next key is interpreted against the keymap) and
/// returns a [`Flow`] verdict.
///
/// Build one with [`widget_claim`] to operate on a concrete widget type.
pub type KeyClaim = Box<dyn for<'a> FnMut(Target<'a, Focus>, KeyChord) -> Flow + Send>;

/// Build a [`KeyClaim`] that operates on the claiming widget as a `W`, mirroring a widget action
/// handler. The claim releases with [`Flow::Done`] if the widget is not a `W`.
pub fn widget_claim<W: Focusable>(
    mut f: impl FnMut(&mut W, &mut CtxMut<'_, Of<W>>, KeyChord) -> Flow + Send + 'static,
) -> KeyClaim {
    Box::new(move |target, chord| {
        target.run::<W, _>(|w, ctx| f(w, ctx, chord)).unwrap_or(Flow::Done)
    })
}

pub(crate) mod sealed {
    use crate::context::Taken;
    use crate::context::Target;

    pub trait Sealed: Sized {
        /// This kind's target out of a taken widget; `None` when it is mounted the other way.
        fn select(taken: Taken<'_>) -> Option<Target<'_, Self>>
        where
            Self: super::Mount;
    }
}

/// How a widget is mounted, fixed by its type through [`Renderable::Mount`]: [`RenderOnly`] or
/// [`Focus`].
pub trait Mount: sealed::Sealed + Copy + Send + Sync + 'static {}

/// Drawn, never focused, takes no keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderOnly;

/// Takes focus and keys, always in a mode. Requires `impl Focusable`; without it the type cannot
/// be mounted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Focus {
    pub(crate) mode: ModeId,
}

impl sealed::Sealed for RenderOnly {
    fn select(taken: Taken<'_>) -> Option<Target<'_, Self>> {
        match taken {
            Taken::RenderOnly(target) => Some(target),
            Taken::Focus(_) => None,
        }
    }
}

impl sealed::Sealed for Focus {
    fn select(taken: Taken<'_>) -> Option<Target<'_, Self>> {
        match taken {
            Taken::Focus(target) => Some(target),
            Taken::RenderOnly(_) => None,
        }
    }
}
impl Mount for RenderOnly {}
impl Mount for Focus {}

/// A widget. A focus widget implements this and [`Focusable`]; `type Mount = Focus` ties them.
pub trait Renderable: Sized + Send + Sync + 'static {
    /// [`RenderOnly`], or [`Focus`] for a type that also implements [`Focusable`].
    type Mount: Mount;

    /// Draws the widget into `area` as it stands. Reads only: what a frame shows is settled
    /// before it is drawn, in [`Self::settle`].
    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>);

    /// Brings state that depends on where the widget is drawn back into agreement with its
    /// sources, against `ctx.area()`.
    ///
    /// Repeated settles with nothing changed in between must queue nothing: the window is
    /// settled again after its writes apply. Runs after every handler; gate anything expensive.
    fn settle(&mut self, _ctx: &mut CtxMut<'_, Of<Self>>) {}
}

pub trait Focusable: Renderable<Mount = Focus> {
    fn on_focus(&mut self) {}

    fn on_blur(&mut self) {}

    /// Where it shows its cursor when drawn in `area`, if it shows one. Asked only of the
    /// focused widget.
    fn cursor(&self, _area: Rect, _ctx: Ctx<'_, Of<Self>>) -> Option<Cursor> {
        None
    }

    /// Receives input no binding took: keys and pastes while focused, mouse events over this
    /// widget.
    fn handle_input(&mut self, _input: &TerminalInput, _ctx: &mut CtxMut<'_, Of<Self>>) {}
}

/// A widget that floats, of either kind.
pub trait Floatable: Renderable {
    /// Where it goes. `None` or an empty area hides it: nothing is blanked, drawn or hit.
    ///
    /// `ctx.placed()` answers for the docked and main widgets and the floats placed before this
    /// one.
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect>;
}

/// A widget placed in its window, and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    pub id: WidgetId,
    pub area: Rect,
    pub floating: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockPosition {
    Top,
    Bottom,
    Left,
    Right,
}

pub struct DockedWidget {
    pub widget: DockedEntry,
    pub position: DockPosition,
    pub size: u16,    // Determines width / height following DockerPosition
    pub priority: u8, // Determines order (e.g., outer bar vs inner bar)
}

impl DockedWidget {
    pub fn new(widget: DockedEntry, position: DockPosition, size: u16, priority: u8) -> Self {
        Self { widget, position, size, priority }
    }
}

pub struct FloatingWidget {
    pub widget: FloatingEntry,
    pub z_index: u8,
}

/// A render-only widget as the window holds it.
pub struct RenderOnlyEntry {
    pub(crate) widget: Box<dyn Erased<RenderOnly>>,
}

impl RenderOnlyEntry {
    pub fn new<W: Renderable<Mount = RenderOnly>>(widget: W) -> Self {
        Self { widget: Box::new(Typed(widget)) }
    }
}

/// A focus widget as the window holds it, with its modes.
pub struct FocusEntry {
    pub(crate) widget: Box<dyn ErasedFocus>,
    pub(crate) modes: ModeStack,
}

impl FocusEntry {
    /// `widget`, in mode `M`.
    pub fn new<M: Mode>(widget: M::Widget) -> Self {
        Self { widget: Box::new(Typed(widget)), modes: ModeStack::new(ModeId::new(M::ID)) }
    }

    /// `widget` in `mode`, which the caller has checked is a mode of its type.
    pub(crate) fn in_mode<W: Focusable>(widget: W, mode: ModeId) -> Self {
        Self { widget: Box::new(Typed(widget)), modes: ModeStack::new(mode) }
    }

    pub fn widget_type(&self) -> TypeId {
        self.widget.widget_type()
    }

    pub fn as_any(&self) -> &dyn Any {
        self.widget.as_any()
    }

    pub fn as_any_mut(&mut self) -> &mut dyn Any {
        self.widget.as_any_mut()
    }
}

pub struct FloatingRenderOnlyEntry {
    pub(crate) widget: Box<dyn ErasedFloat<RenderOnly>>,
}

impl FloatingRenderOnlyEntry {
    pub fn new<W: Floatable<Mount = RenderOnly>>(widget: W) -> Self {
        Self { widget: Box::new(Typed(widget)) }
    }
}

pub struct FloatingFocusEntry {
    pub(crate) widget: Box<dyn ErasedFloatFocus>,
    pub(crate) modes: ModeStack,
}

impl FloatingFocusEntry {
    /// `widget`, in mode `M`.
    pub fn new<M: Mode>(widget: M::Widget) -> Self
    where
        M::Widget: Floatable,
    {
        Self { widget: Box::new(Typed(widget)), modes: ModeStack::new(ModeId::new(M::ID)) }
    }
}

pub enum FocusEntryRef<'a> {
    Standard(&'a FocusEntry),
    Floating(&'a FloatingFocusEntry),
}

impl<'a> FocusEntryRef<'a> {
    pub fn widget_type(&self) -> TypeId {
        self.widget().widget_type()
    }

    pub fn modes(&self) -> &'a ModeStack {
        match *self {
            FocusEntryRef::Standard(entry) => &entry.modes,
            FocusEntryRef::Floating(entry) => &entry.modes,
        }
    }

    pub(crate) fn widget(&self) -> &'a dyn ErasedFocus {
        match *self {
            FocusEntryRef::Standard(entry) => &*entry.widget,
            FocusEntryRef::Floating(entry) => &*entry.widget,
        }
    }
}

pub enum FocusEntryMut<'a> {
    Standard(&'a mut FocusEntry),
    Floating(&'a mut FloatingFocusEntry),
}

impl FocusEntryMut<'_> {
    pub fn widget_type(&self) -> TypeId {
        match self {
            FocusEntryMut::Standard(entry) => entry.widget.widget_type(),
            FocusEntryMut::Floating(entry) => entry.widget.widget_type(),
        }
    }

    pub(crate) fn modes_mut(&mut self) -> &mut ModeStack {
        match self {
            FocusEntryMut::Standard(entry) => &mut entry.modes,
            FocusEntryMut::Floating(entry) => &mut entry.modes,
        }
    }

    pub(crate) fn widget_mut(&mut self) -> &mut dyn ErasedFocus {
        match self {
            FocusEntryMut::Standard(entry) => &mut *entry.widget,
            FocusEntryMut::Floating(entry) => &mut *entry.widget,
        }
    }
}

pub enum DockedEntry {
    RenderOnly(RenderOnlyEntry),
    Focus(FocusEntry),
}

pub enum FloatingEntry {
    RenderOnly(FloatingRenderOnlyEntry),
    Focus(FloatingFocusEntry),
}

impl From<RenderOnlyEntry> for DockedEntry {
    fn from(entry: RenderOnlyEntry) -> Self {
        DockedEntry::RenderOnly(entry)
    }
}

impl From<FocusEntry> for DockedEntry {
    fn from(entry: FocusEntry) -> Self {
        DockedEntry::Focus(entry)
    }
}

impl From<FloatingRenderOnlyEntry> for FloatingEntry {
    fn from(entry: FloatingRenderOnlyEntry) -> Self {
        FloatingEntry::RenderOnly(entry)
    }
}

impl From<FloatingFocusEntry> for FloatingEntry {
    fn from(entry: FloatingFocusEntry) -> Self {
        FloatingEntry::Focus(entry)
    }
}

impl DockedEntry {
    pub fn widget_type_id(&self) -> TypeId {
        match self {
            DockedEntry::RenderOnly(entry) => entry.widget.widget_type(),
            DockedEntry::Focus(entry) => entry.widget.widget_type(),
        }
    }

    pub fn as_any(&self) -> &dyn Any {
        match self {
            DockedEntry::RenderOnly(entry) => entry.widget.as_any(),
            DockedEntry::Focus(entry) => entry.widget.as_any(),
        }
    }

    pub fn as_any_mut(&mut self) -> &mut dyn Any {
        match self {
            DockedEntry::RenderOnly(entry) => entry.widget.as_any_mut(),
            DockedEntry::Focus(entry) => entry.widget.as_any_mut(),
        }
    }

    pub fn as_focus_mut(&mut self) -> Option<FocusEntryMut<'_>> {
        match self {
            DockedEntry::Focus(entry) => Some(FocusEntryMut::Standard(entry)),
            DockedEntry::RenderOnly(_) => None,
        }
    }

    pub fn as_focus(&self) -> Option<FocusEntryRef<'_>> {
        match self {
            DockedEntry::Focus(entry) => Some(FocusEntryRef::Standard(entry)),
            DockedEntry::RenderOnly(_) => None,
        }
    }
}

impl FloatingEntry {
    pub fn widget_type_id(&self) -> TypeId {
        match self {
            FloatingEntry::RenderOnly(entry) => entry.widget.widget_type(),
            FloatingEntry::Focus(entry) => entry.widget.widget_type(),
        }
    }

    pub fn as_any(&self) -> &dyn Any {
        match self {
            FloatingEntry::RenderOnly(entry) => entry.widget.as_any(),
            FloatingEntry::Focus(entry) => entry.widget.as_any(),
        }
    }

    pub fn as_any_mut(&mut self) -> &mut dyn Any {
        match self {
            FloatingEntry::RenderOnly(entry) => entry.widget.as_any_mut(),
            FloatingEntry::Focus(entry) => entry.widget.as_any_mut(),
        }
    }

    pub fn as_focus_mut(&mut self) -> Option<FocusEntryMut<'_>> {
        match self {
            FloatingEntry::Focus(entry) => Some(FocusEntryMut::Floating(entry)),
            FloatingEntry::RenderOnly(_) => None,
        }
    }

    pub fn as_focus(&self) -> Option<FocusEntryRef<'_>> {
        match self {
            FloatingEntry::Focus(entry) => Some(FocusEntryRef::Floating(entry)),
            FloatingEntry::RenderOnly(_) => None,
        }
    }
}
