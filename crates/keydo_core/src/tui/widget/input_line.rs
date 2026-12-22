use std::borrow::Cow;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::Block;
use ratatui::widgets::Widget;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::config::EditorConfig;
use crate::graphemes::next_grapheme_boundary;
use crate::graphemes::prev_grapheme_boundary;
use crate::input::TextInputMapper;
use crate::input::TextInsertConfig;
use crate::input::TextState;
use crate::line_ending::NATIVE_LINE_ENDING;
use crate::selection::Selection;
use crate::term::KeyCode;
use crate::term::TerminalInput;
use crate::tui::widget::cursor::Cursor;
use crate::tui::widget::cursor::CursorStyle;

/// A single line of text input, built on the shared TextState/intent pipeline. A part of the
/// widget that holds it, which passes it the area it is drawn in.
pub struct InputLine {
    text: TextState,
    mapper: TextInputMapper,
    prefix: String,
    block: Option<Block<'static>>,
    cursor_style: CursorStyle,
}

pub struct LineRenderParams<'a> {
    /// Text starting at the first visible grapheme. The line is clipped to the available width.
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

    /// Applies `input` and reports whether it edited the text. Cursor movement returns `false`.
    pub fn edit(&mut self, input: &TerminalInput, editor: &EditorConfig) -> bool {
        if let TerminalInput::Key(key) = input
            && key.modifiers.is_empty()
        {
            let text = self.text.rope.slice(..);
            let cursor = self.text.selection.primary().cursor(text);
            let to = match key.code {
                KeyCode::Home => Some(0),
                KeyCode::End => Some(text.len_chars()),
                KeyCode::Left => Some(prev_grapheme_boundary(text, cursor)),
                KeyCode::Right => Some(next_grapheme_boundary(text, cursor)),
                _ => None,
            };
            if let Some(to) = to {
                self.text.selection = Selection::point(to);
                return false;
            }
        }
        let insert = TextInsertConfig::new(NATIVE_LINE_ENDING, editor.indentation);
        self.mapper.map(input).is_some_and(|intent| self.text.apply_intent(&intent, insert))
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

    pub fn render_with<F>(&self, area: Rect, buf: &mut Buffer, f: F)
    where
        F: for<'a> FnOnce(LineRenderParams<'a>) -> Line<'a>,
    {
        let inner = if let Some(block) = &self.block {
            let inner = block.inner(area);
            block.render(area, buf);
            inner
        } else {
            area
        };

        if inner.is_empty() {
            return;
        }

        let line_area = self.text_area(inner);
        let prefix_width = usize::from(line_area.x - inner.x);
        buf.set_stringn(inner.x, inner.y, &self.prefix, prefix_width, Style::default());
        let (start, _) = self.viewport(line_area.width);
        let text = Cow::from(self.text.rope.byte_slice(start..));
        let line = f(LineRenderParams { text: &text, available_width: line_area.width });
        line.render(line_area, buf);
    }

    fn text_area(&self, inner: Rect) -> Rect {
        let prefix = self.prefix.width().min(usize::from(inner.width - 1)) as u16;
        Rect::new(inner.x + prefix, inner.y, inner.width - prefix, 1)
    }

    /// First visible byte and cursor column. Scroll by whole graphemes, leaving room for the bar.
    fn viewport(&self, width: u16) -> (usize, u16) {
        let rope = self.text.rope.slice(..);
        let cursor = self.text.selection.primary().cursor(rope);
        let before = Cow::from(rope.slice(..cursor));
        let mut start = before.len();
        let mut column = 0;
        for (byte, grapheme) in before.grapheme_indices(true).rev() {
            let next = column + grapheme.width();
            if next >= usize::from(width) {
                break;
            }
            start = byte;
            column = next;
        }
        (start, column as u16)
    }

    fn cursor_position(&self, area: Rect) -> Option<Cursor> {
        if area.is_empty() {
            return None;
        }
        let line = self.text_area(area);
        let (_, column) = self.viewport(line.width);
        let x = line.x + column;
        Some(Cursor::new(ratatui::layout::Position { x, y: area.y }).style(self.cursor_style))
    }
}

impl InputLine {
    /// Draws the line into `area`, inside its block when it has one.
    pub fn render(&self, area: Rect, buf: &mut Buffer) {
        self.render_with(area, buf, |input| Line::from(input.text));
    }

    /// Where its cursor is when the line is drawn in `area`.
    pub fn cursor(&self, area: Rect) -> Option<Cursor> {
        let inner = if let Some(block) = &self.block { block.inner(area) } else { area };
        self.cursor_position(inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::KeyChord;
    use crate::term::KeyModifiers;

    fn press(line: &mut InputLine, code: KeyCode) -> bool {
        let key = KeyChord { code, modifiers: KeyModifiers::empty() };
        line.edit(&TerminalInput::Key(key), &EditorConfig::default())
    }

    #[test]
    fn styled_text_and_cursor_share_the_viewport_inside_the_input_column() {
        let mut line = InputLine::new().with_prefix(": ");
        line.set_text("save_as src/café.rs");
        let mut cells = Buffer::empty(Rect::new(0, 0, 60, 1));
        let column = Rect::new(4, 0, 10, 1);
        line.render_with(column, &mut cells, |input| {
            assert_eq!(input.text, "café.rs");
            assert_eq!(input.available_width, 8);
            Line::styled(input.text, Style::default())
        });
        assert_eq!(cells[(12, 0)].symbol(), "s");
        assert_eq!(line.cursor(column).unwrap().primary.x, 13);
        let narrow = Rect::new(4, 0, 1, 1);
        line.render(narrow, &mut cells);
        assert_eq!(line.cursor(narrow).unwrap().primary.x, 4);
        assert!(line.cursor(Rect::default()).is_none());
    }

    #[test]
    fn a_long_line_scrolls_to_its_cursor_without_cutting_a_wide_character() {
        let area = Rect::new(0, 0, 6, 1);
        let mut line = InputLine::new().with_prefix("> ");
        line.set_text("/dir/界x");
        let mut cells = Buffer::empty(area);
        line.render(area, &mut cells);
        assert_eq!(cells[(2, 0)].symbol(), "界");
        assert_eq!(cells[(4, 0)].symbol(), "x");
        assert_eq!(line.cursor(area).unwrap().primary.x, 5);

        assert!(!press(&mut line, KeyCode::Home));
        assert_eq!(line.cursor(area).unwrap().primary.x, 2);
        assert!(!press(&mut line, KeyCode::Right));
        assert!(press(&mut line, KeyCode::Char('a')));
        assert_eq!(line.text(), "/adir/界x");
        assert!(!press(&mut line, KeyCode::End));
        assert!(!press(&mut line, KeyCode::Left));
        assert!(press(&mut line, KeyCode::Backspace));
        assert_eq!(line.text(), "/adir/x");
    }
}
