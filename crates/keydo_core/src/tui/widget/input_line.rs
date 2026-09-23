use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::Block;
use ratatui::widgets::Widget;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::context::ExecutionContext;
use crate::input::TextInputMapper;
use crate::input::TextState;
use crate::term::TerminalInput;
use crate::tui::widget::CurrentWidgetContext;
use crate::tui::widget::Focusable;
use crate::tui::widget::Renderable;
use crate::tui::widget::ViewContext;
use crate::tui::widget::cursor::Cursor;
use crate::tui::widget::cursor::CursorStyle;

/// Simple single-line text input widget built on the shared TextState/intent pipeline.
pub struct InputLine {
    text: TextState,
    mapper: TextInputMapper,
    prefix: String,
    block: Option<Block<'static>>,
    cursor_style: CursorStyle,
}

pub struct LineRenderParams<'a> {
    pub text: &'a str,
    pub available_width: u16,
}

impl Default for InputLine {
    fn default() -> Self {
        Self {
            text: TextState::new(),
            mapper: TextInputMapper::default(),
            prefix: String::new(),
            block: None,
            cursor_style: CursorStyle::Bar,
        }
    }
}

impl InputLine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies `input` to the line; true if the text or cursor changed.
    pub fn edit(&mut self, input: &TerminalInput, ctx: &mut dyn ExecutionContext) -> bool {
        self.mapper
            .map(input)
            .is_some_and(|intent| self.text.apply_intent(&intent, (&ctx.config().editor).into()))
    }

    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = prefix.into();
        self
    }

    pub fn with_block(mut self, block: Block<'static>) -> Self {
        self.block = Some(block);
        self
    }

    pub fn with_mapper(mut self, mapper: TextInputMapper) -> Self {
        self.mapper = mapper;
        self
    }

    pub fn with_cursor_style(mut self, style: CursorStyle) -> Self {
        self.cursor_style = style;
        self
    }

    pub fn text(&self) -> String {
        self.text.to_string()
    }

    pub fn set_text(&mut self, value: impl AsRef<str>) {
        self.text = value.as_ref().parse().unwrap();
    }

    /// Return a mutable reference to the inner text state for advanced usage.
    pub fn text_state_mut(&mut self) -> &mut TextState {
        &mut self.text
    }

    pub fn render_with<F>(&mut self, area: Rect, buf: &mut Buffer, _ctx: &ViewContext, f: F)
    where
        F: FnOnce(LineRenderParams<'_>) -> Line<'static>,
    {
        let inner = if let Some(block) = &self.block {
            let inner = block.inner(area);
            block.render(area, buf);
            inner
        } else {
            area
        };

        if inner.height == 0 || inner.width == 0 {
            return;
        }

        let prompt = &self.prefix;
        let prompt_width = UnicodeWidthStr::width(prompt.as_str()) as u16;
        let x0 = inner.x;
        let y = inner.y;

        if prompt_width > 0 && x0 < inner.right() {
            buf.set_string(x0, y, prompt, Style::default());
        }

        let available = inner.width.saturating_sub(prompt_width);
        if available == 0 {
            return;
        }

        let text = self.text.to_string();
        let line = f(LineRenderParams { text: text.as_str(), available_width: available });
        let line_area = Rect { x: x0 + prompt_width, y, width: available, height: 1 };
        line.render(line_area, buf);
    }

    fn render_inner(&self, area: Rect, buf: &mut Buffer) {
        if area.height == 0 || area.width == 0 {
            return;
        }

        let prompt = &self.prefix;
        let prompt_width = UnicodeWidthStr::width(prompt.as_str()) as u16;
        let x0 = area.x;
        let y = area.y;

        // Render prefix
        if prompt_width > 0 && x0 < area.right() {
            buf.set_string(x0, y, prompt, ratatui::style::Style::default());
        }

        // Render text truncated to available space.
        let available = area.width.saturating_sub(prompt_width);
        if available == 0 {
            return;
        }

        let text = self.text.to_string();
        let truncated = truncate_to_width(&text, available as usize);
        buf.set_string(x0 + prompt_width, y, truncated.as_str(), Style::default());
    }

    fn cursor_position(&self, area: Rect) -> Option<Cursor> {
        if area.height == 0 || area.width == 0 {
            return None;
        }

        let prompt = &self.prefix;
        let prompt_width = UnicodeWidthStr::width(prompt.as_str()) as u16;

        let rope = &self.text.rope;
        let cursor_char = self.text.selection.primary().cursor(rope.slice(..));
        let prefix = rope.slice(..cursor_char).to_string();
        let text_width = UnicodeWidthStr::width(prefix.as_str()) as u16;

        let x = area.x + prompt_width + text_width;
        let y = area.y;

        if x >= area.right() {
            return Some(
                Cursor::new(ratatui::layout::Position { x: area.right().saturating_sub(1), y })
                    .style(self.cursor_style),
            );
        }

        Some(Cursor::new(ratatui::layout::Position { x, y }).style(self.cursor_style))
    }
}

impl Renderable for InputLine {
    fn render(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        _ctx: &ViewContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
        let inner = if let Some(block) = &self.block {
            let inner = block.inner(area);
            block.render(area, buf);
            inner
        } else {
            area
        };

        self.render_inner(inner, buf);
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Focusable for InputLine {
    fn cursor(&self, area: Rect, _ctx: &ViewContext) -> Option<Cursor> {
        let inner = if let Some(block) = &self.block { block.inner(area) } else { area };
        self.cursor_position(inner)
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut dyn ExecutionContext) {
        self.edit(input, ctx);
    }
}

fn truncate_to_width(text: &str, max_width: usize) -> String {
    if UnicodeWidthStr::width(text) <= max_width {
        return text.to_string();
    }

    let mut width = 0;
    let mut out = String::new();
    for g in text.graphemes(true) {
        let g_width = UnicodeWidthStr::width(g);
        if width + g_width > max_width {
            break;
        }
        width += g_width;
        out.push_str(g);
    }
    out
}

#[cfg(test)]
mod tests {
    // Intentionally left empty: widget tests are integration-heavy; behavior is covered
    // via core input and command palette integration.
}
