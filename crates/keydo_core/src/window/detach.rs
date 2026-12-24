//! Detaching a widget from the window store.
//!
//! While one widget holds an exclusive `&mut` (to settle, or to handle an action,
//! an event or input), the engine hands out a `&Window` so that widget can read
//! every *other* widget through its context. To keep that borrow sound, the in-flight
//! widget is *detached* — lifted out of its store slot, leaving `None` behind — so
//! the `&Window` scans cannot reach it.
//!
//! Laying a window out and drawing it only read, so they detach nothing.
//!
//! A widget is placed just before it is lifted out, while the window can still ask it
//! where it goes, and that is the area its handler is given.
//!
//! Detaching also records the widget in [`Window::detached`]: who it is, where it was
//! placed, and how it is docked. Identity reads go through
//! `Window::active_widget_optional` and the split of the window through the record,
//! both consulting it before the store, so they still answer while the slot is empty.
//!
//! Store-direct identity reads are safe when they take `&mut Window`, since a
//! detach borrows the window for its whole duration.

use std::any::Any;

use ratatui::layout::Rect;

use crate::context::Effects;
use crate::context::Own;
use crate::context::Rt;
use crate::context::Taken;
use crate::context::Target;
use crate::context::WindowAt;
use crate::tui::widget::DockPosition;
use crate::tui::widget::DockedEntry;
use crate::tui::widget::DockedWidget;
use crate::tui::widget::FloatingEntry;
use crate::tui::widget::FloatingWidget;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::WidgetId;
use crate::window::FocusId;
use crate::window::Window;
use crate::window::handle::ActiveWidget;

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
    pub(super) placed: Option<Rect>,
    /// How a docked widget is docked, which splitting the window needs while it is out.
    pub(super) docked: Option<(DockPosition, u16)>,
}

/// A widget lifted out of its store slot for the duration of its own settle or
/// handler. While it is held here the store slot is `None`, so a
/// `&Window` handed to a context cannot reach it —
/// which is what makes the `&Window` borrow sound against this widget's `&mut`.
/// Always put it back with [`Window::restore_widget`].
pub(crate) enum TakenWidget {
    Docked(WidgetId, DockedWidget),
    Floating(WidgetId, FloatingWidget),
    Main(FocusId, FocusEntry),
}

impl TakenWidget {
    /// This widget's `WidgetId`, regardless of where it sits in the store.
    fn widget_id(&self) -> WidgetId {
        match self {
            TakenWidget::Docked(id, _) | TakenWidget::Floating(id, _) => *id,
            TakenWidget::Main(focus_id, _) => focus_id.widget_id(),
        }
    }

    /// The record to hold in [`Window::detached`] while this widget is out, so
    /// window reads that would hit the emptied slot can answer from it instead.
    fn detach_record(&self, placed: Option<Rect>) -> DetachedWidget {
        let widget_id = self.widget_id();
        let active = match self {
            TakenWidget::Docked(_, docked) => match &docked.widget {
                DockedEntry::Focus(e) => {
                    Some((e.widget.widget_type(), e.widget.widget_name(), e.modes.current()))
                }
                DockedEntry::RenderOnly(_) => None,
            },
            TakenWidget::Floating(_, floating) => match &floating.widget {
                FloatingEntry::Focus(e) => {
                    Some((e.widget.widget_type(), e.widget.widget_name(), e.modes.current()))
                }
                FloatingEntry::RenderOnly(_) => None,
            },
            TakenWidget::Main(_, e) => {
                Some((e.widget.widget_type(), e.widget.widget_name(), e.modes.current()))
            }
        }
        .map(|(widget_type, widget_name, mode)| {
            ActiveWidget::new(FocusId::new(widget_id), widget_type, widget_name, mode)
        });
        let docked = match self {
            TakenWidget::Docked(_, docked) => Some((docked.position, docked.size)),
            TakenWidget::Floating(..) | TakenWidget::Main(..) => None,
        };
        DetachedWidget { widget_id, active, placed, docked }
    }

    /// The widget with what its call runs with: `window` without it, and `effects` to queue into.
    pub(crate) fn target<'a>(
        &'a mut self,
        rt: Rt<'a>,
        window: &'a Window,
        effects: &'a mut Effects,
    ) -> Taken<'a> {
        let id = self.widget_id();
        let at = WindowAt::outside_a_pass(window);
        match self {
            TakenWidget::Main(_, e)
            | TakenWidget::Docked(_, DockedWidget { widget: DockedEntry::Focus(e), .. }) => {
                let own = Own::focus(id, e.modes.current());
                Taken::Focus(Target::focus(&mut *e.widget, rt, at, own, effects))
            }
            TakenWidget::Floating(_, FloatingWidget { widget: FloatingEntry::Focus(e), .. }) => {
                let own = Own::focus(id, e.modes.current());
                Taken::Focus(Target::focus(&mut *e.widget, rt, at, own, effects))
            }
            TakenWidget::Docked(_, DockedWidget { widget: DockedEntry::RenderOnly(e), .. }) => {
                Taken::RenderOnly(Target::render_only(&mut *e.widget, rt, at, id, effects))
            }
            TakenWidget::Floating(
                _,
                FloatingWidget { widget: FloatingEntry::RenderOnly(e), .. },
            ) => Taken::RenderOnly(Target::render_only(&mut *e.widget, rt, at, id, effects)),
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
        rt: Rt<'_>,
        widget_id: WidgetId,
        f: impl FnOnce(&mut TakenWidget, &Window) -> R,
    ) -> Option<R> {
        let placed = self.area_of(rt, widget_id);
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
    fn take_widget(&mut self, widget_id: WidgetId, placed: Option<Rect>) -> Option<TakenWidget> {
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
                %restoring,
                recorded = %record.widget_id,
                "restore: detach record names a different widget"
            ),
            None => tracing::error!(%restoring, "restore: no detach record"),
        }
        const VANISHED: &str = "restore: slot vanished mid-detach; widget dropped";
        match taken {
            TakenWidget::Docked(id, w) => match self.docked_widgets.get_mut(&id) {
                Some(slot) => *slot = Some(w),
                None => tracing::error!(widget_id = %id, VANISHED),
            },
            TakenWidget::Floating(id, w) => match self.floating_widgets.get_mut(&id) {
                Some(slot) => *slot = Some(w),
                None => tracing::error!(widget_id = %id, VANISHED),
            },
            // The main slot is a field rather than a map entry, so it cannot go
            // missing.
            TakenWidget::Main(_, e) => self.main_widget.1 = Some(e),
        }
    }

    /// The widget out of its slot for its own call, if one is.
    pub(crate) fn out_for_call(&self) -> Option<WidgetId> {
        self.detached.as_ref().map(|out| out.widget_id)
    }

    /// The widget `widget_id` names, unless it is out for its own call.
    pub(crate) fn widget_any(&self, widget_id: WidgetId) -> Option<&dyn Any> {
        if let Some(Some(docked)) = self.docked_widgets.get(&widget_id) {
            return Some(docked.widget.as_any());
        }
        if let Some(Some(floating)) = self.floating_widgets.get(&widget_id) {
            return Some(floating.widget.as_any());
        }
        let (main, entry) = &self.main_widget;
        entry.as_ref().filter(|_| main.widget_id() == widget_id).map(FocusEntry::as_any)
    }

    /// Every widget in the window: the main widget, then docked, then floating.
    pub(crate) fn widget_ids(&self) -> impl Iterator<Item = WidgetId> + '_ {
        std::iter::once(self.main_widget.0.widget_id())
            .chain(self.docked_widgets.keys().copied())
            .chain(self.floating_widgets.keys().copied())
    }
}
