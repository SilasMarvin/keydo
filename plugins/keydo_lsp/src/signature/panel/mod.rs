use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::mode::ModeId;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Position;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::layout::Size;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::theme::ui;
use keydo_core::tui::markdown::CodeHighlighter;
use keydo_core::tui::markdown::FenceHighlighter;
use keydo_core::tui::markdown::Header;
use keydo_core::tui::popup::MarkdownPanel;
use keydo_core::tui::popup::PopupFrame;
use keydo_core::tui::popup::Side;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::RenderOnly;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::editor::Editor;
use keydo_types::BufferId;

use super::Signature;

const WIDTH: u16 = 72;
/// Rows of documentation under the signature: a reminder, not the manual.
const DOC_ROWS: u16 = 3;

#[derive(Default)]
pub struct SignaturePanel {
    signature: Option<Signature>,
    /// The buffer and mode the answer was asked in, so [`Self::settle`] can tell when it
    /// stopped being about what is on screen.
    asked_in: Option<(BufferId, ModeId)>,
    /// The label shown and where in the text the cursor was when it first showed, so typing
    /// the arguments along the line does not slide it along.
    anchor: Option<(String, usize)>,
}

impl SignaturePanel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a signature asked about `buffer_id` is showing.
    pub fn is_about(&self, buffer_id: BufferId) -> bool {
        self.signature.is_some() && self.asked_in.is_some_and(|(asked, _)| asked == buffer_id)
    }

    /// Shows `signature`, or closes if there is none — which is how the server saying
    /// "not in a call any more" reaches the screen.
    ///
    /// An answer to an edit that was not typed keeps the mode already recorded, and opens
    /// nothing when there is none.
    pub fn show(
        &mut self,
        signature: Option<Signature>,
        buffer_id: BufferId,
        typed_in: Option<ModeId>,
    ) {
        let mode = typed_in.or(self.asked_in.map(|(_, mode)| mode));
        self.asked_in = mode.filter(|_| signature.is_some()).map(|mode| (buffer_id, mode));
        self.signature = signature.filter(|_| self.asked_in.is_some());
    }

    /// The signature over its documentation.
    fn docs(signature: &Signature) -> MarkdownPanel<'_> {
        let language = signature.language.as_deref();
        let header = Header::Code { code: signature.label.trim(), language };
        MarkdownPanel::new(header, signature.documentation.as_deref().unwrap_or_default())
    }

    /// Holds on to where in the text the signature first showed, until its label changes or
    /// the cursor leaves that row.
    fn settle_anchor(&mut self, ctx: Ctx<'_, InWindow>) {
        let Some(label) = self.signature.as_ref().map(|signature| signature.label.as_str()) else {
            self.anchor = None;
            return;
        };
        let cursor = (|| {
            let main = ctx.main_widget();
            let area = ctx.area_of(main.id())?;
            let editor = ctx.read_main::<Editor>()?;
            let laid = editor.document().laid(area, Some(main.mode()), ctx);
            let cursor = editor.document().selection().primary().cursor(laid.text());
            let row = |char_idx| laid.cell_of(char_idx).map(|cell| cell.y);
            let held = self.anchor.as_ref().is_some_and(|(held, at)| {
                held == label && row(*at).is_some_and(|at| Some(at) == row(cursor))
            });
            Some((cursor, held))
        })();
        match cursor {
            Some((_, true)) => {}
            Some((cursor, false)) => self.anchor = Some((label.to_string(), cursor)),
            None => self.anchor = None,
        }
    }

    /// The cell the text it holds on to is drawn in.
    fn anchored(&self, ctx: Ctx<'_, InWindow>) -> Option<Position> {
        let (_, at) = self.anchor.as_ref()?;
        let editor = ctx.read_main::<Editor>()?;
        let mode = Some(ctx.main_widget().mode());
        editor.document().laid(ctx.main_area(), mode, ctx).cell_of(*at)
    }

    /// Over the line being typed within `main`, clear of `avoid`, its text from where the
    /// signature first showed on that row.
    fn area(
        &self,
        main: Rect,
        avoid: impl IntoIterator<Item = Rect>,
        cursor: Option<Position>,
        anchored: Option<Position>,
    ) -> Rect {
        let Some(docs) = self.signature.as_ref().map(Self::docs).filter(|docs| !docs.is_empty())
        else {
            return Rect::default();
        };
        let text = cursor.map(|cursor| anchored.filter(|at| at.y == cursor.y).unwrap_or(cursor));
        let width = docs.wanted_width().min(WIDTH).min(main.width);
        let height = docs
            .header_rows(width)
            .saturating_add(DOC_ROWS)
            .saturating_add(PopupFrame::CHROME.height);
        docs.beside(main, avoid, text, Size { width: WIDTH, height }, Side::Above)
    }
}

/// `lines` with the bytes `start..end` of the text they spell, a line apart, drawn in `style`
/// too.
fn picked_out(
    lines: Vec<Line<'static>>,
    (start, end): (usize, usize),
    style: Style,
) -> Vec<Line<'static>> {
    let mut at = 0;
    let mut picked = Vec::new();
    for line in lines {
        let mut spans = Vec::new();
        for span in line.spans {
            let (from, to) = (at, at + span.content.len());
            at = to;
            let (low, high) = (start.clamp(from, to) - from, end.clamp(from, to) - from);
            let text = span.content.as_ref();
            for (part, stands_out) in
                [(&text[..low], false), (&text[low..high], true), (&text[high..], false)]
            {
                if !part.is_empty() {
                    let style = if stands_out { span.style.patch(style) } else { span.style };
                    spans.push(Span::styled(part.to_string(), style));
                }
            }
        }
        at += 1;
        picked.push(Line::from(spans));
    }
    picked
}

impl Renderable for SignaturePanel {
    type Mount = RenderOnly;

    /// Closes itself once the window has left the buffer or the mode it was asked in.
    fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
        if let Some((buffer_id, mode)) = self.asked_in {
            let (buffer, focused) = (ctx.active_buffer_id(), ctx.focused_widget());
            if !super::still_wanted((buffer_id, mode), buffer, focused.mode()) {
                self.show(None, buffer_id, None);
            }
        }
        self.settle_anchor(ctx.in_window());
    }

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        let Some(signature) = &self.signature else {
            return;
        };
        let docs = Self::docs(signature);
        let theme = ctx.runtime().theme();
        let base = FenceHighlighter::new(ctx.runtime().languages(), theme);
        let stands_out = theme.get(ui::SIGNATURE_ACTIVE);
        let label = signature.label.trim();
        // Offsets into the label, which the header holds trimmed.
        let lead = signature.label.len() - signature.label.trim_start().len();
        let active = signature
            .active
            .map(|(start, end)| (start.saturating_sub(lead), end.saturating_sub(lead)));
        let highlight = |language: Option<&str>, code: &str| {
            if code != label {
                return base.highlight(language, code);
            }
            let lines = base
                .highlight(language, code)
                .unwrap_or_else(|| code.lines().map(|line| Line::raw(line.to_string())).collect());
            Some(match active {
                Some(active) => picked_out(lines, active, stands_out),
                None => lines,
            })
        };
        docs.render(area, buf, theme, &highlight, None);
    }
}

impl Floatable for SignaturePanel {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        let beneath = ctx.placed().filter(|placed| placed.floating).map(|placed| placed.area);
        let anchored = self.anchored(ctx.in_window());
        Some(self.area(ctx.main_area(), beneath, ctx.cursor(), anchored))
    }
}

#[cfg(test)]
mod tests;
