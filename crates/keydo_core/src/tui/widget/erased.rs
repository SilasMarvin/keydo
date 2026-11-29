//! Widgets as the window stores them: each erased to its mount kind, so the window can call one
//! without knowing its type, and each call handed the context typed by that widget.

use std::any::Any;
use std::any::TypeId;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::context::Ctx;
use crate::context::CtxMut;
use crate::context::Effects;
use crate::context::Own;
use crate::context::Rt;
use crate::context::WindowAt;
use crate::term::TerminalInput;
use crate::tui::widget::Floatable;
use crate::tui::widget::Focus;
use crate::tui::widget::Focusable;
use crate::tui::widget::Renderable;
use crate::tui::widget::cursor::Cursor;

/// A widget of type `W`, which the erased traits are implemented on.
pub(crate) struct Typed<W>(pub(crate) W);

pub(crate) trait Erased<K>: Any + Send + Sync {
    fn render(&self, area: Rect, buf: &mut Buffer, rt: Rt<'_>, at: WindowAt<'_>, own: Own<K>);
    fn settle(&mut self, rt: Rt<'_>, at: WindowAt<'_>, own: Own<K>, effects: &mut Effects);
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn widget_type(&self) -> TypeId;
}

impl<W: Renderable> Erased<W::Mount> for Typed<W> {
    fn render(
        &self,
        area: Rect,
        buf: &mut Buffer,
        rt: Rt<'_>,
        at: WindowAt<'_>,
        own: Own<W::Mount>,
    ) {
        self.0.render(area, buf, Ctx::at(rt, at, own));
    }

    fn settle(&mut self, rt: Rt<'_>, at: WindowAt<'_>, own: Own<W::Mount>, effects: &mut Effects) {
        self.0.settle(&mut CtxMut::new(Ctx::at(rt, at, own), effects));
    }

    fn as_any(&self) -> &dyn Any {
        &self.0
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        &mut self.0
    }

    fn widget_type(&self) -> TypeId {
        TypeId::of::<W>()
    }
}

pub(crate) trait ErasedFocus: Erased<Focus> {
    fn on_focus(&mut self);
    fn on_blur(&mut self);
    fn cursor(&self, area: Rect, rt: Rt<'_>, at: WindowAt<'_>, own: Own<Focus>) -> Option<Cursor>;
    fn handle_input(
        &mut self,
        input: &TerminalInput,
        rt: Rt<'_>,
        at: WindowAt<'_>,
        own: Own<Focus>,
        effects: &mut Effects,
    );
}

impl<W: Focusable> ErasedFocus for Typed<W> {
    fn on_focus(&mut self) {
        self.0.on_focus();
    }

    fn on_blur(&mut self) {
        self.0.on_blur();
    }

    fn cursor(&self, area: Rect, rt: Rt<'_>, at: WindowAt<'_>, own: Own<Focus>) -> Option<Cursor> {
        self.0.cursor(area, Ctx::at(rt, at, own))
    }

    fn handle_input(
        &mut self,
        input: &TerminalInput,
        rt: Rt<'_>,
        at: WindowAt<'_>,
        own: Own<Focus>,
        effects: &mut Effects,
    ) {
        self.0.handle_input(input, &mut CtxMut::new(Ctx::at(rt, at, own), effects));
    }
}

pub(crate) trait ErasedFloat<K>: Erased<K> {
    fn place(&self, rt: Rt<'_>, at: WindowAt<'_>, own: Own<K>) -> Option<Rect>;
}

impl<W: Floatable> ErasedFloat<W::Mount> for Typed<W> {
    fn place(&self, rt: Rt<'_>, at: WindowAt<'_>, own: Own<W::Mount>) -> Option<Rect> {
        self.0.place(Ctx::at(rt, at, own))
    }
}

pub(crate) trait ErasedFloatFocus: ErasedFocus + ErasedFloat<Focus> {}
impl<T: ErasedFocus + ErasedFloat<Focus>> ErasedFloatFocus for T {}
