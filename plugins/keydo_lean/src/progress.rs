//! Which lines the server is still checking, from `$/lean/fileProgress`, drawn as a bar in the
//! gutter: the warning colour while it checks them, the error colour where checking stopped.

use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::mark::MarkNamespace;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::tui::widget::document::gutter::GutterItem;
use keydo_core::tui::widget::document::gutter::GutterLine;
use keydo_core::tui::widget::document::gutter::GutterLines;
use keydo_core::tui::widget::document::gutter::GutterRenderer;
use keydo_core::tui::widget::document::provider::DocumentView;
use keydo_lsp::extension::Notified;
use keydo_lsp::extension::Stopped;
use keydo_stdx::range::Range;
use ropey::RopeSlice;
use serde_json::Value;

use crate::LeanPlugin;

const FILE_PROGRESS: &str = "$/lean/fileProgress";
/// Left of the diagnostic signs.
const BAR_ORDER: i32 = -30;

/// The lines the server is still checking, as marks so they move with the text in between.
pub struct Processing;

impl MarkNamespace for Processing {
    const NAME: &'static str = "keydo_lean.processing";
    type Payload = Kind;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Checking,
    /// Checking stopped here and will not go on.
    Stopped,
}

/// The char ranges of `text` a `fileProgress` names, each from the start of its first line to
/// the end of its last.
fn processing(params: &Value, text: RopeSlice) -> Vec<(Range, Kind)> {
    let Some(processing) = params["processing"].as_array() else { return Vec::new() };
    let line_start = |line: u64| {
        usize::try_from(line).map_or(text.len_chars(), |line| {
            if line < text.len_lines() { text.line_to_char(line) } else { text.len_chars() }
        })
    };
    processing
        .iter()
        .filter_map(|range| {
            let kind = match range["kind"].as_u64() {
                Some(2) => Kind::Stopped,
                _ => Kind::Checking,
            };
            let start = range["range"]["start"]["line"].as_u64()?;
            let end = &range["range"]["end"];
            // An end at a line's first column stops before that line.
            let last = end["line"].as_u64()? + u64::from(end["character"].as_u64() != Some(0));
            let range = Range { start: line_start(start), end: line_start(last) };
            (range.start < range.end).then_some((range, kind))
        })
        .collect()
}

impl LeanPlugin {
    pub(crate) fn on_server_notified(
        &mut self,
        notified: &Notified,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        if notified.method != FILE_PROGRESS || notified.server != self.server {
            return Ok(());
        }
        let Some(path) = &notified.path else { return Ok(()) };
        for buffer_id in ctx.buffers().holding_file(path) {
            let Some(buffer) = ctx.buffers().get(buffer_id) else { continue };
            let mut buffer = buffer.write();
            let marks = processing(&notified.params, buffer.rope().slice(..));
            buffer.marks_mut().get_mut::<Processing>().replace_all(marks);
        }
        ctx.dispatch().redraw();
        Ok(())
    }

    /// Takes the bars away when the server stops, since it will not report on those lines again.
    pub(crate) fn on_server_stopped(
        &mut self,
        stopped: &Stopped,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        if stopped.server != self.server {
            return Ok(());
        }
        for buffer_id in &stopped.buffer_ids {
            let Some(buffer) = ctx.buffers().get(*buffer_id) else { continue };
            buffer.write().marks_mut().get_mut::<Processing>().clear();
        }
        ctx.dispatch().redraw();
        Ok(())
    }
}

/// A bar beside each line the server is still checking, in buffers it has reported on.
pub struct ProgressGutter;

impl GutterRenderer for ProgressGutter {
    fn enabled(&self, _ctx: Ctx<'_, Global>, doc: DocumentView<'_>, _lines: &GutterLines) -> bool {
        doc.marks.get::<Processing>().is_some()
    }

    fn width(&self, _ctx: Ctx<'_, Global>, _doc: DocumentView<'_>, _lines: &GutterLines) -> u16 {
        1
    }

    fn on_line(
        &self,
        ctx: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        _lines: &GutterLines,
        line: &GutterLine,
        items: &mut Vec<GutterItem>,
    ) {
        let kind = (!line.is_virtual).then(|| kind_on_line(doc, line.doc_line)).flatten();
        let span = match kind {
            Some(kind) => {
                let theme = ctx.runtime().theme();
                let (scope, fallback) = match kind {
                    Kind::Checking => ("warning", Color::Yellow),
                    Kind::Stopped => ("error", Color::Red),
                };
                let color = theme.try_get(scope).and_then(|style| style.fg).unwrap_or(fallback);
                Span::styled("▎", Style::new().fg(color))
            }
            None => Span::raw(" "),
        };
        items.push(GutterItem { order: BAR_ORDER, span });
    }
}

/// The worst of what the server says about `doc_line`: stopped over still checking.
fn kind_on_line(doc: DocumentView<'_>, doc_line: usize) -> Option<Kind> {
    if doc_line >= doc.text.len_lines() {
        return None;
    }
    let start = doc.text.line_to_char(doc_line);
    let end = doc.text.try_line_to_char(doc_line + 1).unwrap_or(doc.text.len_chars() + 1);
    let tree = doc.marks.get::<Processing>()?;
    tree.overlapping_with(Range { start, end: end.max(start + 1) }).map(|(_, kind)| *kind).max()
}

#[cfg(test)]
mod tests {
    use ropey::Rope;
    use serde_json::json;

    use super::*;

    fn lines(text: &str, params: Value) -> Vec<(String, Kind)> {
        let rope = Rope::from_str(text);
        processing(&params, rope.slice(..))
            .into_iter()
            .map(|(range, kind)| (rope.slice(range.start..range.end).to_string(), kind))
            .collect()
    }

    fn range(start: (u64, u64), end: (u64, u64), kind: u64) -> Value {
        json!({
            "range": {
                "start": { "line": start.0, "character": start.1 },
                "end": { "line": end.0, "character": end.1 },
            },
            "kind": kind,
        })
    }

    #[test]
    fn a_range_covers_whole_lines_and_stops_before_a_line_it_ends_at_the_start_of() {
        let text = "a\nb\nc\nd\n";
        let params = json!({ "processing": [range((0, 0), (2, 0), 1), range((2, 0), (2, 1), 2)] });

        assert_eq!(
            lines(text, params),
            [("a\nb\n".to_string(), Kind::Checking), ("c\n".to_string(), Kind::Stopped)]
        );
    }

    #[test]
    fn a_range_past_the_end_stops_at_the_end_and_nothing_left_is_no_marks() {
        let params = json!({ "processing": [range((1, 0), (9, 0), 1)] });
        assert_eq!(lines("a\nb\n", params), [("b\n".to_string(), Kind::Checking)]);

        assert_eq!(lines("a\n", json!({ "processing": [] })), []);
    }
}
