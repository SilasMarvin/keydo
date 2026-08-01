//! Detaching a widget from the window store.
//!
//! While one widget holds an exclusive `&mut` (to render or handle an event),
//! the runtime hands out a `&Window` so that widget can read every *other*
//! widget: by handle ([`Window::read_focus`] / [`Window::read_render`]), by
//! type ([`Window::iter_focus`] / [`Window::iter_render`]), or as the window's
//! primary surface ([`Window::main_ref`]). To keep that
//! borrow sound, the in-flight widget is *detached* — lifted out of its store
//! slot, leaving `None` behind — so the `&Window` scans cannot reach it.
//!
//! Detaching also records the widget's identity in [`Window::detached`], so
//! reads that would otherwise miss the emptied slot ([`Window::focused_widget`],
//! [`Window::main_widget_info`]) can answer from the record instead. That keeps
//! the hole invisible above `Window`: nothing downstream carries a "who is
//! detached" token.

use std::any::Any;
use std::any::TypeId;

use crate::mode::ModeId;
use crate::tui::widget::CurrentWidget;
use crate::tui::widget::CurrentWidgetRenderContext;
use crate::tui::widget::DockedEntry;
use crate::tui::widget::DockedWidget;
use crate::tui::widget::FloatingEntry;
use crate::tui::widget::FloatingWidget;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::Focusable;
use crate::tui::widget::Renderable;
use crate::tui::widget::WidgetId;
use crate::tui::widget::WidgetRenderInfo;
use crate::window::ActiveWidget;
use crate::window::FocusHandle;
use crate::window::FocusId;
use crate::window::RenderHandle;
use crate::window::Window;

/// A widget lifted out of its store slot for the duration of its own render or
/// event/input handler. While it is held here the store slot is `None`, so a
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
                DockedEntry::Render(_) => None,
            },
            TakenWidget::Floating(_, w) => match &mut w.widget {
                FloatingEntry::Focus(e) => Some(&mut *e.widget),
                FloatingEntry::Render(_) => None,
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
    /// rebuilding a [`CurrentWidgetRenderContext`].
    fn current_mode(&self) -> Option<ModeId> {
        match self {
            TakenWidget::Docked(_, w) => match &w.widget {
                DockedEntry::Focus(e) => Some(e.modes.current()),
                DockedEntry::Render(_) => None,
            },
            TakenWidget::Floating(_, w) => match &w.widget {
                FloatingEntry::Focus(e) => Some(e.modes.current()),
                FloatingEntry::Render(_) => None,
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

    /// This widget's focus identity, or `None` if it is render-only. Recorded in
    /// [`Window::detached`] while the widget is out, so window reads that would
    /// hit the emptied slot can answer from it instead.
    fn active_widget(&self) -> Option<ActiveWidget> {
        let mode = self.current_mode()?;
        Some(ActiveWidget::new(FocusId::new(self.widget_id()), self.widget_type(), mode))
    }

    /// Rebuild the per-widget render context for this detached widget. Derived
    /// from the widget itself (not `main_widget_info`, which would observe the
    /// `None` slot while this is out).
    pub(crate) fn render_context(&self, id: WidgetId) -> CurrentWidgetRenderContext {
        match self.current_mode() {
            None => CurrentWidgetRenderContext::new(CurrentWidget::Render(WidgetRenderInfo::new(
                id,
                self.widget_type(),
            ))),
            Some(mode) => CurrentWidgetRenderContext::new(CurrentWidget::Focus(ActiveWidget::new(
                FocusId::new(id),
                self.widget_type(),
                mode,
            ))),
        }
    }
}

impl Window {
    /// Detach the widget with `widget_id` from its store slot, leaving the slot
    /// `None` and recording the widget's identity in [`Window::detached`]. Call
    /// [`Self::restore_widget`] to put it back. Used to give the widget an
    /// exclusive `&mut` while a `&Window` (with it absent) backs the
    /// render/execution context.
    pub(crate) fn take_widget(&mut self, widget_id: WidgetId) -> Option<TakenWidget> {
        let taken = self.detach_from_store(widget_id)?;
        self.detached = taken.active_widget();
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
    pub(crate) fn restore_widget(&mut self, taken: TakenWidget) {
        match taken {
            TakenWidget::Docked(id, w) => {
                if let Some(slot) = self.docked_widgets.get_mut(&id) {
                    *slot = Some(w);
                }
            }
            TakenWidget::Floating(id, w) => {
                if let Some(slot) = self.floating_widgets.get_mut(&id) {
                    *slot = Some(w);
                }
            }
            TakenWidget::Main(_, e) => {
                self.main_widget.1 = Some(e);
            }
        }
        self.detached = None;
    }

    // ----- Reads: address one widget by handle -----

    /// The focusable widget `handle` names, if it is present and still of type
    /// `W`. The read counterpart to `WindowContext::with_focus`.
    ///
    /// `None` means one of: the widget was removed, it is the widget currently
    /// detached (you cannot read yourself — you already hold the `&mut`), or its
    /// type no longer matches. The latter two are logged; a removed widget is
    /// ordinary lifecycle and stays quiet.
    pub fn read_focus<W: Focusable>(&self, handle: FocusHandle<W>) -> Option<&W> {
        self.read_widget(handle.id().widget_id())
    }

    /// The renderable widget `handle` names. See [`Self::read_focus`].
    pub fn read_render<W: Renderable>(&self, handle: RenderHandle<W>) -> Option<&W> {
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
    /// splash screen, say) or is mid-render. This is the window's primary
    /// surface — distinct from [`Window::focused_widget`], which follows
    /// overlays.
    ///
    /// Unlike [`Self::read_focus`], a type mismatch here is an ordinary answer
    /// rather than a bug, so it is not logged.
    pub fn main_ref<W: Focusable>(&self) -> Option<&W> {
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
    pub fn iter_focus<W: Focusable>(&self) -> impl Iterator<Item = (FocusHandle<W>, &W)> + '_ {
        self.iter_focusables().filter_map(|(focus_id, widget)| {
            Some((FocusHandle::new(focus_id), widget.as_any().downcast_ref::<W>()?))
        })
    }

    /// Every present renderable widget of concrete type `W` (including focus
    /// widgets, which are renderable too), paired with its handle. See
    /// [`Self::iter_focus`] for the ordering caveat.
    pub fn iter_render<W: Renderable>(&self) -> impl Iterator<Item = (RenderHandle<W>, &W)> + '_ {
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
