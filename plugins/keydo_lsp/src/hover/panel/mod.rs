use keydo_core::action::WidgetActionOutcome;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Position;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::layout::Size;
use keydo_core::tui::markdown::FenceHighlighter;
use keydo_core::tui::markdown::Header;
use keydo_core::tui::popup::MarkdownPanel;
use keydo_core::tui::popup::Scroll;
use keydo_core::tui::popup::ScrollDirection;
use keydo_core::tui::popup::Side;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::Focus;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::editor::Editor;
use keydo_types::BufferId;

const WIDTH: u16 = 72;

/// What a server said about a symbol, over the editor until the cursor moves off it.
pub struct HoverPanel {
    /// What it said, as markdown.
    contents: String,
    /// The buffer and cursor offset this answer was asked for at.
    asked_at: (BufferId, usize),
    scroll: Scroll,
}

impl HoverPanel {
    pub(crate) fn new(contents: String, asked_at: (BufferId, usize)) -> Self {
        Self { contents, asked_at, scroll: Scroll::default() }
    }

    /// Shows another answer from its first line.
    pub(crate) fn show(&mut self, contents: String, asked_at: (BufferId, usize)) {
        *self = Self::new(contents, asked_at);
    }

    pub(crate) fn scroll_down(
        &mut self,
        _: &(),
        _: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        self.scroll_by_half(ScrollDirection::Down);
        Ok(WidgetActionOutcome::done())
    }

    pub(crate) fn scroll_up(
        &mut self,
        _: &(),
        _: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        self.scroll_by_half(ScrollDirection::Up);
        Ok(WidgetActionOutcome::done())
    }

    /// Asks for the text to move half the height it is shown at.
    pub(crate) fn scroll_by_half(&mut self, direction: ScrollDirection) {
        self.scroll.ask(direction);
    }

    /// The buffer and cursor offset of the editor it is attached to, now.
    fn cursor(ctx: Ctx<'_, Of<Self>>) -> Option<(BufferId, usize)> {
        let host = ctx.host()?.typed::<Editor>()?;
        let document = ctx.read(host.handle())?.document();
        let guard = document.buffer().read();
        Some((guard.id(), document.selection().primary().cursor(guard.rope().slice(..))))
    }

    /// Over the cursor's line, clear of the code it describes, its text from the cursor's
    /// column.
    fn area(
        &self,
        main: Rect,
        avoid: impl IntoIterator<Item = Rect>,
        cursor: Option<Position>,
    ) -> Rect {
        let most = Size { width: WIDTH, height: main.height };
        self.panel().beside(main, avoid, cursor, most, Side::Above)
    }

    /// What it shows: a server's hover leads with the signature, fenced.
    fn panel(&self) -> MarkdownPanel<'_> {
        MarkdownPanel::new(Header::OpeningFences, &self.contents)
    }
}

impl Renderable for HoverPanel {
    type Mount = Focus;

    /// Closes itself once the cursor has moved off what it describes.
    fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
        if still_describes(self.asked_at, Self::cursor(ctx.read_only())) {
            if self.scroll.is_asked() {
                // Against where the panel now goes; hidden, nowhere.
                let (shown, total) =
                    ctx.area().map(|area| self.panel().rows(area)).unwrap_or_default();
                self.scroll.settle(shown, total);
            }
            return;
        }
        ctx.remove();
    }

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        let theme = ctx.runtime().theme();
        let highlight = FenceHighlighter::new(ctx.runtime().languages(), theme);
        let panel = MarkdownPanel::new(Header::OpeningFences, &self.contents);
        panel.render(area, buf, theme, &highlight, Some(&self.scroll));
    }
}

fn still_describes(asked_at: (BufferId, usize), cursor: Option<(BufferId, usize)>) -> bool {
    cursor == Some(asked_at)
}

impl Focusable for HoverPanel {}

impl Floatable for HoverPanel {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        let beneath = ctx.placed().filter(|placed| placed.floating).map(|placed| placed.area);
        Some(self.area(ctx.main_area(), beneath, ctx.cursor()))
    }
}

#[cfg(test)]
mod tests;
