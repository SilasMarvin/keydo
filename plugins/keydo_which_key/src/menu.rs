//! The menu itself: a row for each key, in as many columns as it takes to stay short.

use keydo_core::action::registry::ActionRegistry;
use keydo_core::keymap::KeySequence;
use keydo_core::keymap::continuation::ContinuedGroup;
use keydo_core::keymap::continuation::KeyContinuation;
use keydo_core::keymap::continuation::KeyContinuations;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::layout::Size;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::theme::Theme;
use keydo_core::theme::ui;
use keydo_core::tui::popup::PopupFrame;
use keydo_core::tui::popup::bottom_right;

/// Between a key and what it does.
const KEY_GAP: u16 = 2;
/// Between two columns.
const COLUMN_GAP: u16 = 3;
/// Where what a key does is cut off, so that one long title does not cost the menu a column.
const MAX_DOES_WIDTH: u16 = 32;

pub(crate) struct Menu {
    heading: String,
    rows: Vec<Row>,
    key_width: u16,
    column_width: u16,
}

struct Row {
    key: String,
    does: String,
}

impl Row {
    fn new(key: &KeyContinuation, actions: &ActionRegistry) -> Self {
        let binding = key.binding.as_ref().map(|binding| binding.title_in(actions).to_owned());
        let does: Vec<String> =
            binding.into_iter().chain(key.group.as_ref().map(group_text)).collect();
        Self { key: key.chord.to_string(), does: does.join(" ") }
    }
}

/// `+Git`, or `+6 keys` for a group with no name.
fn group_text(group: &ContinuedGroup) -> String {
    match (&group.title, group.key_count) {
        (Some(title), _) => format!("+{title}"),
        (None, 1) => "+1 key".to_owned(),
        (None, keys) => format!("+{keys} keys"),
    }
}

fn width(text: &str) -> u16 {
    Span::raw(text).width().try_into().unwrap_or(u16::MAX)
}

fn widest<'a>(texts: impl Iterator<Item = &'a String>) -> u16 {
    texts.map(|text| width(text)).max().unwrap_or(0)
}

impl Menu {
    pub(crate) fn new(continuations: &KeyContinuations, actions: &ActionRegistry) -> Self {
        let typed = KeySequence::from(continuations.typed.as_slice());
        let heading = match &continuations.title {
            Some(title) => format!(" {typed} > {title} "),
            None => format!(" {typed} "),
        };
        let rows: Vec<Row> = continuations.keys.iter().map(|key| Row::new(key, actions)).collect();
        let key_width = widest(rows.iter().map(|row| &row.key));
        let does_width = widest(rows.iter().map(|row| &row.does)).min(MAX_DOES_WIDTH);
        let column_width = key_width.saturating_add(KEY_GAP).saturating_add(does_width);
        Self { heading, rows, key_width, column_width }
    }

    /// In the bottom-right corner of `bounds`, at most half as tall while more columns fit.
    /// `None` when there is no room for a row.
    pub(crate) fn place(&self, bounds: Rect) -> Option<Rect> {
        let room = PopupFrame::inner(bounds);
        if room.is_empty() {
            return None;
        }
        let short = (bounds.height / 2).saturating_sub(PopupFrame::CHROME.height).max(1);
        let columns = self.columns(short, room.width);
        let height = self.count().div_ceil(columns).min(room.height);
        let columns = self.columns(height, room.width);

        let content = columns * self.column_width.saturating_add(COLUMN_GAP) - COLUMN_GAP;
        let heading = width(&self.heading).saturating_sub(2 * PopupFrame::PADDING);
        let width = content.max(heading).min(room.width) + PopupFrame::CHROME.width;
        Some(bottom_right(bounds, Size::new(width, height + PopupFrame::CHROME.height)))
    }

    pub(crate) fn render(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let inner = PopupFrame::inner(area);
        if inner.is_empty() {
            return;
        }
        let columns = self.columns(inner.height, inner.width);
        let shown = usize::from(columns) * usize::from(inner.height);
        let mut block = PopupFrame::block(theme).title(self.heading.as_str());
        let hidden = self.rows.len().saturating_sub(shown);
        if hidden > 0 {
            block = block.title_bottom(Line::from(format!(" {hidden} more ")).right_aligned());
        }
        block.render(area, buf);

        let (key_style, does_style) = (theme.get(ui::HEADING), theme.get(ui::TEXT));
        let does_x = self.key_width.saturating_add(KEY_GAP);
        for (column, rows) in (0..columns).zip(self.rows.chunks(usize::from(inner.height))) {
            let x = inner.x + column * (self.column_width.saturating_add(COLUMN_GAP));
            for (y, row) in (inner.y..).zip(rows) {
                let cells = Rect { x, y, width: self.column_width, height: 1 }.intersection(inner);
                Span::styled(row.key.as_str(), key_style).render(cells, buf);
                let does = Rect { x: x.saturating_add(does_x), ..cells }.intersection(cells);
                Span::styled(row.does.as_str(), does_style).render(does, buf);
            }
        }
    }

    fn count(&self) -> u16 {
        self.rows.len().try_into().unwrap_or(u16::MAX)
    }

    /// How many columns of `height` rows the menu takes, of those that fit in `width`.
    fn columns(&self, height: u16, width: u16) -> u16 {
        let pitch = self.column_width.saturating_add(COLUMN_GAP);
        let fitting = (width.saturating_add(COLUMN_GAP) / pitch).max(1);
        self.count().div_ceil(height).clamp(1, fitting)
    }
}
