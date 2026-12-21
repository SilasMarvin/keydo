//! Underlining the abbreviations still being typed.

use keydo_core::context::Ctx;
use keydo_core::context::Global;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::tui::widget::document::decoration::DecorationProvider;
use keydo_core::tui::widget::document::decoration::DecorationSink;
use keydo_core::tui::widget::document::decoration::Visible;
use keydo_core::tui::widget::document::provider::DocumentView;

use crate::tracker::Pending;

/// Above syntax, below diagnostics.
const PENDING_PRIORITY: i32 = 150;

pub(crate) struct PendingUnderline;

impl PendingUnderline {
    fn pending<'a>(doc: &DocumentView<'a>) -> Option<&'a Pending> {
        let pending = doc.buffer_ext.get::<Pending>()?;
        (!pending.is_empty() && pending.version == doc.epoch).then_some(pending)
    }
}

impl DecorationProvider for PendingUnderline {
    fn enabled(&self, _: Ctx<'_, Global>, doc: DocumentView<'_>) -> bool {
        Self::pending(&doc).is_some()
    }

    /// Drawn only in the mode each was typed in.
    fn decorate(
        &self,
        _: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        visible: &Visible,
        sink: &mut DecorationSink,
    ) {
        let Some(pending) = Self::pending(&doc) else { return };
        for tracked in pending.iter().filter(|tracked| Some(tracked.origin.mode) == visible.mode) {
            sink.range_highlight(tracked.range(), Style::new().underlined(), PENDING_PRIORITY);
        }
    }
}
