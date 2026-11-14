//! Detaching a widget from the window store.
//!
//! While one widget holds an exclusive `&mut` (to settle, or to handle an action,
//! an event or input), the runtime hands out a `&Window` so that widget can read
//! every *other* widget: by handle ([`Window::read_focus`] / [`Window::read_render`]),
//! by type ([`Window::iter_focus`] / [`Window::iter_render`]), or as the window's
//! primary surface ([`Window::main_ref`]). To keep that borrow sound, the in-flight
//! widget is *detached* — lifted out of its store slot, leaving `None` behind — so
//! the `&Window` scans cannot reach it.
//!
//! Laying a window out and drawing it only read, so they detach nothing.
//!
//! A widget is placed just before it is lifted out, while the window can still ask it
//! where it goes, and that is the seat its handler is given.
//!
//! Detaching also records the widget in [`Window::detached`]: who it is, where it was
//! placed, and how it is docked. Identity reads go through
//! `Window::active_widget_optional` and the split of the window through the record,
//! both consulting it before the store, so they still answer while the slot is empty.
//!
//! Store-direct identity reads are safe when they take `&mut Window`, since a
//! detach borrows the window for its whole duration.

use std::any::Any;
use std::any::TypeId;

use crate::mode::ModeId;
use crate::tui::widget::CurrentWidget;
use crate::tui::widget::CurrentWidgetContext;
use crate::tui::widget::DockPosition;
use crate::tui::widget::DockedEntry;
use crate::tui::widget::DockedWidget;
use crate::tui::widget::FloatingEntry;
use crate::tui::widget::FloatingWidget;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::Focusable;
use crate::tui::widget::Renderable;
use crate::tui::widget::ViewEnv;
use crate::tui::widget::WidgetId;
use crate::tui::widget::WidgetInfo;
use crate::window::ActiveWidget;
use crate::window::FocusHandle;
use crate::window::FocusId;
use crate::window::Placed;
use crate::window::RenderHandle;
use crate::window::Window;

/// What [`Window::detached`] holds while a widget is out.
///
/// `widget_id` is recorded for *every* detach, so the single-detach guard in
/// [`Window::take_widget`] arms regardless of what kind of widget is out.
/// `active` is the focus identity, which a render-only widget does not have —
/// keeping the two apart is what stops "nothing is detached" and "a render-only
/// widget is detached" from looking identical.
pub(super) struct DetachedWidget {
    pub(super) widget_id: WidgetId,
    pub(super) active: Option<ActiveWidget>,
    /// Where it went as it was lifted out. `None` when it was hidden.
    pub(super) placed: Option<Placed>,
    /// How a docked widget is docked, which splitting the window needs while it is out.
    pub(super) docked: Option<(DockPosition, u16)>,
}

/// A widget lifted out of its store slot for the duration of its own settle or
/// handler. While it is held here the store slot is `None`, so a
/// `&Window` handed to a context cannot reach it via any of the reads below —
/// which is what makes the `&Window` borrow sound against this widget's `&mut`.
/// Always put it back with [`Window::restore_widget`].
pub(crate) enum TakenWidget {
    Docked(WidgetId, DockedWidget),
    Floating(WidgetId, FloatingWidget),
    Main(FocusId, FocusEntry),
}

impl TakenWidget {
    pub(crate) fn as_any_mut(&mut self) -> &mut dyn Any {
        match self {
            TakenWidget::Docked(_, w) => w.widget.as_any_mut(),
            TakenWidget::Floating(_, w) => w.widget.as_any_mut(),
            TakenWidget::Main(_, e) => e.as_any_mut(),
        }
    }

    pub(crate) fn as_focus_mut(&mut self) -> Option<&mut dyn Focusable> {
        match self {
            TakenWidget::Docked(_, w) => match &mut w.widget {
                DockedEntry::Focus(e) => Some(&mut *e.widget),
                DockedEntry::RenderOnly(_) => None,
            },
            TakenWidget::Floating(_, w) => match &mut w.widget {
                FloatingEntry::Focus(e) => Some(&mut *e.widget),
                FloatingEntry::RenderOnly(_) => None,
            },
            TakenWidget::Main(_, e) => Some(&mut *e.widget),
        }
    }

    pub(crate) fn as_renderable_mut(&mut self) -> &mut dyn Renderable {
        match self {
            TakenWidget::Docked(_, w) => w.widget.as_renderable_mut(),
            TakenWidget::Floating(_, w) => w.widget.as_renderable_mut(),
            TakenWidget::Main(_, e) => &mut *e.widget,
        }
    }

    pub(crate) fn widget_type(&self) -> TypeId {
        match self {
            TakenWidget::Docked(_, w) => w.widget.widget_type_id(),
            TakenWidget::Floating(_, w) => w.widget.widget_type_id(),
            TakenWidget::Main(_, e) => e.widget_type,
        }
    }

    /// The current mode of the widget if it is focusable (`None` for a
    /// render-only widget). Doubles as the render/focus discriminant when
    /// rebuilding a [`CurrentWidgetContext`].
    fn current_mode(&self) -> Option<ModeId> {
        match self {
            TakenWidget::Docked(_, w) => match &w.widget {
                DockedEntry::Focus(e) => Some(e.modes.current()),
                DockedEntry::RenderOnly(_) => None,
            },
            TakenWidget::Floating(_, w) => match &w.widget {
                FloatingEntry::Focus(e) => Some(e.modes.current()),
                FloatingEntry::RenderOnly(_) => None,
            },
            TakenWidget::Main(_, e) => Some(e.modes.current()),
        }
    }

    /// This widget's `WidgetId`, regardless of where it sits in the store.
    fn widget_id(&self) -> WidgetId {
        match self {
            TakenWidget::Docked(id, _) | TakenWidget::Floating(id, _) => *id,
            TakenWidget::Main(focus_id, _) => focus_id.widget_id(),
        }
    }

    /// The record to hold in [`Window::detached`] while this widget is out, so
    /// window reads that would hit the emptied slot can answer from it instead.
    fn detach_record(&self, placed: Option<Placed>) -> DetachedWidget {
        let widget_id = self.widget_id();
        let active = self
            .current_mode()
            .map(|mode| ActiveWidget::new(FocusId::new(widget_id), self.widget_type(), mode));
        let docked = match self {
            TakenWidget::Docked(_, docked) => Some((docked.position, docked.size)),
            TakenWidget::Floating(..) | TakenWidget::Main(..) => None,
        };
        DetachedWidget { widget_id, active, placed, docked }
    }

    /// The per-widget render context for this detached widget, built from the
    /// widget itself so it describes whichever slot is out — docked, floating or
    /// main.
    pub(crate) fn current_widget_context(&self, id: WidgetId) -> CurrentWidgetContext {
        match self.current_mode() {
            None => CurrentWidgetContext::new(CurrentWidget::RenderOnly(WidgetInfo::new(
                id,
                self.widget_type(),
            ))),
            Some(mode) => CurrentWidgetContext::new(CurrentWidget::Focus(ActiveWidget::new(
                FocusId::new(id),
                self.widget_type(),
                mode,
            ))),
        }
    }
}

impl Window {
    /// Run `f` with `widget_id` detached: it gets an exclusive `&mut` to the
    /// widget plus a `&Window` that cannot reach it, which is what makes the two
    /// borrows disjoint. The widget is placed first, while it is in its slot, and is
    /// always put back before this returns. `None` if it isn't in the store.
    ///
    /// This is the only way to detach — [`Self::take_widget`] and
    /// [`Self::restore_widget`] are private to this module so the pair cannot be
    /// split across call sites and a widget cannot be left out. (A panic inside
    /// `f` would still leak it; handler panics are already fatal to the editor,
    /// so there is no unwind guard.)
    pub(crate) fn with_detached<R>(
        &mut self,
        env: &ViewEnv,
        widget_id: WidgetId,
        f: impl FnOnce(&mut TakenWidget, &Window) -> R,
    ) -> Option<R> {
        let placed = self.placed(env, widget_id);
        let mut taken = self.take_widget(widget_id, placed)?;
        let result = f(&mut taken, self);
        self.restore_widget(taken);
        Some(result)
    }

    /// Detach the widget with `widget_id` from its store slot, leaving the slot
    /// `None` and recording the widget in [`Window::detached`].
    ///
    /// Asserts rather than `debug_assert`s: a second detach overwrites the record,
    /// and the first restore then clears it, leaving a slot no read can resolve.
    fn take_widget(&mut self, widget_id: WidgetId, placed: Option<Placed>) -> Option<TakenWidget> {
        assert!(
            self.detached.is_none(),
            "nested detach: the detach record holds one widget at a time"
        );
        let taken = self.detach_from_store(widget_id)?;
        self.detached = Some(taken.detach_record(placed));
        Some(taken)
    }

    fn detach_from_store(&mut self, widget_id: WidgetId) -> Option<TakenWidget> {
        if let Some(slot) = self.docked_widgets.get_mut(&widget_id)
            && let Some(w) = slot.take()
        {
            return Some(TakenWidget::Docked(widget_id, w));
        }
        if let Some(slot) = self.floating_widgets.get_mut(&widget_id)
            && let Some(w) = slot.take()
        {
            return Some(TakenWidget::Floating(widget_id, w));
        }
        if self.main_widget.0.widget_id() == widget_id
            && let Some(e) = self.main_widget.1.take()
        {
            return Some(TakenWidget::Main(self.main_widget.0, e));
        }
        None
    }

    /// Put a [`TakenWidget`] back into the slot it came from and clear the
    /// detach record.
    ///
    /// The record is cleared only when it names the widget coming back, so a
    /// mismatch leaves the recorded widget resolvable rather than un-recording a
    /// detach that is still out.
    ///
    /// A missing slot means the widget was removed mid-detach. No path does that
    /// today — removals arrive as [`crate::window::WindowOp`]s, applied after the
    /// handler returns — and the widget is dropped here if one ever does.
    fn restore_widget(&mut self, taken: TakenWidget) {
        let restoring = taken.widget_id();
        match &self.detached {
            Some(record) if record.widget_id == restoring => self.detached = None,
            Some(record) => tracing::error!(
                restoring,
                recorded = record.widget_id,
                "restore: detach record names a different widget"
            ),
            None => tracing::error!(restoring, "restore: no detach record"),
        }
        const VANISHED: &str = "restore: slot vanished mid-detach; widget dropped";
        match taken {
            TakenWidget::Docked(id, w) => match self.docked_widgets.get_mut(&id) {
                Some(slot) => *slot = Some(w),
                None => tracing::error!(widget_id = id, VANISHED),
            },
            TakenWidget::Floating(id, w) => match self.floating_widgets.get_mut(&id) {
                Some(slot) => *slot = Some(w),
                None => tracing::error!(widget_id = id, VANISHED),
            },
            // The main slot is a field rather than a map entry, so it cannot go
            // missing.
            TakenWidget::Main(_, e) => self.main_widget.1 = Some(e),
        }
    }

    // ----- Reads: address one widget by handle -----

    /// The focusable widget `handle` names, if it is present and still of type
    /// `W`. The read counterpart to `WindowContext::with_focus`.
    ///
    /// `None` means one of: the widget was removed, it is the widget currently
    /// detached (you cannot read yourself — you already hold the `&mut`), or its
    /// type no longer matches. The latter two are logged; a removed widget is
    /// ordinary lifecycle and stays quiet.
    pub(crate) fn read_focus<W: Focusable>(&self, handle: FocusHandle<W>) -> Option<&W> {
        self.read_widget(handle.id().widget_id())
    }

    /// The renderable widget `handle` names. See [`Self::read_focus`].
    pub(crate) fn read_render<W: Renderable>(&self, handle: RenderHandle<W>) -> Option<&W> {
        self.read_widget(handle.id())
    }

    fn read_widget<W: 'static>(&self, widget_id: WidgetId) -> Option<&W> {
        match self.resolve(widget_id) {
            Resolved::Present(any) => match any.downcast_ref::<W>() {
                Some(widget) => Some(widget),
                None => {
                    tracing::error!(widget_id, "read: widget is not the expected type");
                    None
                }
            },
            Resolved::Detached => {
                tracing::debug!(widget_id, "read: widget is in flight, so it reads as absent");
                None
            }
            Resolved::Missing => None,
        }
    }

    /// Where `widget_id` lands in the store. Telling detached apart from missing
    /// is what lets [`Self::read_widget`] report the useful cases and stay quiet
    /// about the routine one.
    fn resolve(&self, widget_id: WidgetId) -> Resolved<'_> {
        if let Some(slot) = self.docked_widgets.get(&widget_id) {
            return Resolved::of(slot.as_ref().map(|w| w.widget.as_any()));
        }
        if let Some(slot) = self.floating_widgets.get(&widget_id) {
            return Resolved::of(slot.as_ref().map(|w| w.widget.as_any()));
        }
        if self.main_widget.0.widget_id() == widget_id {
            return Resolved::of(self.main_widget.1.as_ref().map(FocusEntry::as_any));
        }
        Resolved::Missing
    }

    /// The main widget as `&W`, or `None` if the main widget isn't a `W` (a
    /// splash screen, say) or is out of its slot. This is the window's primary
    /// surface — distinct from [`Window::focused_widget`], which follows
    /// overlays.
    ///
    /// Unlike [`Self::read_focus`], a type mismatch here is an ordinary answer
    /// rather than a bug, so it is not logged.
    pub(crate) fn main_ref<W: Focusable>(&self) -> Option<&W> {
        self.main_widget.1.as_ref()?.as_focusable().as_any().downcast_ref::<W>()
    }

    // ----- Scans: every widget of a type -----

    /// Every present focusable widget of concrete type `W`, paired with the
    /// handle that addresses it — so a scan can feed `WindowContext::with_focus`
    /// without a second lookup.
    ///
    /// Yields in a stable layout order (main, then docked by priority, then
    /// floating by z-index), but that order carries **no semantic ranking**:
    /// `.next()` is not "the important one". For the window's primary surface use
    /// [`Self::main_ref`]; for the widget the user is typing into, resolve
    /// [`Window::focused_widget`]. The widget currently in flight never appears.
    pub(crate) fn iter_focus<W: Focusable>(
        &self,
    ) -> impl Iterator<Item = (FocusHandle<W>, &W)> + '_ {
        self.iter_focusables().filter_map(|(focus_id, widget)| {
            Some((FocusHandle::new(focus_id), widget.as_any().downcast_ref::<W>()?))
        })
    }

    /// Every present renderable widget of concrete type `W` (including focus
    /// widgets, which are renderable too), paired with its handle. See
    /// [`Self::iter_focus`] for the ordering caveat.
    pub(crate) fn iter_render<W: Renderable>(
        &self,
    ) -> impl Iterator<Item = (RenderHandle<W>, &W)> + '_ {
        self.iter_renderables().filter_map(|(widget_id, widget)| {
            Some((RenderHandle::new(widget_id), widget.as_any().downcast_ref::<W>()?))
        })
    }

    /// Every present widget as `&dyn Renderable` with its id, in layout order.
    /// Skips detached slots.
    fn iter_renderables(&self) -> impl Iterator<Item = (WidgetId, &dyn Renderable)> + '_ {
        let main = self
            .main_widget
            .1
            .as_ref()
            .map(|e| (self.main_widget.0.widget_id(), e.as_renderable()));
        let docked = self
            .docked_widgets
            .iter()
            .filter_map(|(id, slot)| Some((*id, slot.as_ref()?.widget.as_renderable())));
        let floating = self
            .floating_widgets
            .iter()
            .filter_map(|(id, slot)| Some((*id, slot.as_ref()?.widget.as_renderable())));
        main.into_iter().chain(docked).chain(floating)
    }

    /// Every present focusable widget as `&dyn Focusable` with its focus id, in
    /// the same order as [`Self::iter_renderables`]. Skips detached and
    /// render-only widgets, so every id it yields is a valid [`FocusHandle`]
    /// target.
    fn iter_focusables(&self) -> impl Iterator<Item = (FocusId, &dyn Focusable)> + '_ {
        let main = self.main_widget.1.as_ref().map(|e| (self.main_widget.0, e.as_focusable()));
        let docked = self.docked_widgets.iter().filter_map(|(id, slot)| {
            Some((FocusId::new(*id), slot.as_ref()?.widget.as_focusable()?))
        });
        let floating = self.floating_widgets.iter().filter_map(|(id, slot)| {
            Some((FocusId::new(*id), slot.as_ref()?.widget.as_focusable()?))
        });
        main.into_iter().chain(docked).chain(floating)
    }
}

/// Where a widget id lands in the store.
enum Resolved<'a> {
    /// Present in its slot.
    Present(&'a dyn Any),
    /// The slot exists but is empty — this is the widget currently in flight.
    Detached,
    /// No such widget in this window.
    Missing,
}

impl<'a> Resolved<'a> {
    fn of(slot: Option<&'a dyn Any>) -> Self {
        match slot {
            Some(any) => Resolved::Present(any),
            None => Resolved::Detached,
        }
    }
}
