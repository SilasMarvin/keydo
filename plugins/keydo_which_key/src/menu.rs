//! The menu itself: a row for each key, in as many columns as it takes to stay short.

use keydo_core::keymap::KeyChord;
use keydo_core::keymap::KeySequence;
use keydo_core::keymap::continuation::ContinuedGroup;
use keydo_core::keymap::continuation::KeyContinuation;
use keydo_core::keymap::continuation::KeyContinuations;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Position;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::layout::Size;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::theme::Theme;
use keydo_core::theme::ui;
use keydo_core::tui::popup::PopupFrame;
use keydo_core::tui::popup::bottom_left;
use keydo_core::tui::popup::bottom_right;
use keydo_core::tui::popup::top_right;

/// Between a key and its label.
const KEY_GAP: u16 = 2;
/// Between two columns.
const COLUMN_GAP: u16 = 3;
/// The widest a label is drawn, so that one long title does not cost the menu a column.
const MAX_LABEL_WIDTH: u16 = 32;

pub(crate) struct Menu {
    heading: String,
    rows: Vec<Row>,
    key_width: u16,
    column_width: u16,
}

struct Row {
    key: String,
    label: String,
}

impl Row {
    fn new(key: &KeyContinuation) -> Self {
        let group = key.group.as_ref().map(group_text);
        let label = match (key.title.as_deref(), group) {
            // The group is kept whole: it says that the key waits for another.
            (Some(title), Some(group)) => {
                let room = MAX_LABEL_WIDTH.saturating_sub(width(&group).saturating_add(1));
                format!("{} {group}", fit(title, room)).trim_start().to_owned()
            }
            (Some(title), None) => title.to_owned(),
            (None, group) => group.unwrap_or_default(),
        };
        Self { key: key.chord.to_string(), label: fit(&label, MAX_LABEL_WIDTH) }
    }

    /// For every character that has no row of its own.
    fn other(title: &str) -> Self {
        Self { key: "…".to_owned(), label: fit(title, MAX_LABEL_WIDTH) }
    }
}

/// `text` in at most `room` columns, ending in `…` when it is cut.
fn fit(text: &str, room: u16) -> String {
    let mut text = text.to_owned();
    if width(&text) > room {
        while width(&text) >= room && text.pop().is_some() {}
        if room > 0 {
            text.push('…');
        }
    }
    text
}

/// `+Git`, or `+6 keys` for a group with no title.
fn group_text(group: &ContinuedGroup) -> String {
    match (&group.title, group.key_count) {
        (Some(title), _) => format!("+{title}"),
        (None, 1) => "+1 key".to_owned(),
        (None, keys) => format!("+{keys} keys"),
    }
}

/// The keys typed and what they lead to. An action that no key ran has only its title.
pub(crate) fn heading(typed: &[KeyChord], title: Option<&str>) -> String {
    let keys = KeySequence::from(typed);
    match title {
        Some(title) if typed.is_empty() => format!(" {title} "),
        Some(title) => format!(" {keys} > {title} "),
        None => format!(" {keys} "),
    }
}

fn width(text: &str) -> u16 {
    Span::raw(text).width().try_into().unwrap_or(u16::MAX)
}

fn widest<'a>(texts: impl Iterator<Item = &'a String>) -> u16 {
    texts.map(|text| width(text)).max().unwrap_or(0)
}

impl Menu {
    pub(crate) fn new(continuations: &KeyContinuations) -> Self {
        let heading = heading(&continuations.typed, continuations.title.as_deref());
        let other = continuations.other.as_deref().map(Row::other);
        let rows: Vec<Row> = continuations.keys.iter().map(Row::new).chain(other).collect();
        let key_width = widest(rows.iter().map(|row| &row.key));
        let label_width = widest(rows.iter().map(|row| &row.label));
        let column_width = key_width.saturating_add(KEY_GAP).saturating_add(label_width);
        Self { heading, rows, key_width, column_width }
    }

    /// In the bottom-right corner of `bounds`, or another if `cursor` is there and one is clear of
    /// it. At most half as tall while more columns fit. `None` when there is no room for a row.
    pub(crate) fn place(&self, bounds: Rect, cursor: Option<Position>) -> Option<Rect> {
        let room = PopupFrame::inner(bounds);
        if room.is_empty() {
            return None;
        }
        let short = (bounds.height / 2).saturating_sub(PopupFrame::CHROME.height).max(1);
        let columns = self.columns(short, room.width);
        let height = self.count().div_ceil(columns).min(room.height);
        // Rounding the height up can leave a column empty.
        let columns = self.columns(height, room.width);

        let content = columns * self.column_width.saturating_add(COLUMN_GAP) - COLUMN_GAP;
        let heading = width(&self.heading).saturating_sub(2 * PopupFrame::PADDING);
        let width = content.max(heading).min(room.width) + PopupFrame::CHROME.width;
        let size = Size::new(width, height + PopupFrame::CHROME.height);
        let corners = [bottom_right, bottom_left, top_right].map(|corner| corner(bounds, size));
        let covers_cursor = |area: &Rect| cursor.is_some_and(|cursor| area.contains(cursor));
        Some(corners.into_iter().find(|area| !covers_cursor(area)).unwrap_or(corners[0]))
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
        let footer = format!(" {hidden} more ");
        if hidden > 0 && width(&footer) <= area.width - 2 * PopupFrame::BORDER {
            block = block.title_bottom(Line::from(footer).right_aligned());
        }
        block.render(area, buf);

        let (key_style, label_style) = (theme.get(ui::HEADING), theme.get(ui::TEXT));
        let label_x = self.key_width.saturating_add(KEY_GAP);
        for (column, rows) in (0..columns).zip(self.rows.chunks(usize::from(inner.height))) {
            let x = inner.x + column * (self.column_width.saturating_add(COLUMN_GAP));
            for (y, row) in (inner.y..).zip(rows) {
                let cells = Rect { x, y, width: self.column_width, height: 1 }.intersection(inner);
                Span::styled(row.key.as_str(), key_style).render(cells, buf);
                let label = Rect { x: x.saturating_add(label_x), ..cells }.intersection(cells);
                Span::styled(row.label.as_str(), label_style).render(label, buf);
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
