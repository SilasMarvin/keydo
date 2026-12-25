use keydo_core::config::EditorConfig;
use keydo_core::extensions::Extensions;
use keydo_core::mark::store::MarkStore;
use keydo_core::mode::ModeId;
use keydo_core::test::engine;
use keydo_core::transaction::Transaction;
use keydo_types::WindowId;
use ropey::Rope;

use super::*;
use crate::table::Table;
use crate::tracker::Origin;

const WINDOW: WindowId = WindowId::new(1);

const INSERT: ModeId = ModeId::new("test.insert");

/// The ranges underlined for `\al`, typed in window 1, when drawn in `window`.
fn underlined_in(window: WindowId) -> Vec<(usize, usize)> {
    let table = Table::lean();
    let mut text = Rope::new();
    let mut pending = Pending::default();
    for key in ["\\", "a", "l"] {
        let end = text.len_chars();
        let transaction = Transaction::change(&text, [(end, end, Some(key.into()))].into_iter());
        transaction.apply(&mut text);
        let origin = Origin { window: WINDOW, mode: INSERT };
        pending.follow(transaction.changes(), pending.version + 1, Some((origin, '\\')), &table);
    }
    let version = pending.version;
    let mut extensions = Extensions::new();
    extensions.insert(pending);
    let marks = MarkStore::new();
    let mut doc = DocumentView::for_test(text.slice(..), &marks, &extensions, 3, window);
    doc.epoch = version;
    let mut sink = DecorationSink::default();
    engine::providing(EditorConfig::default(), |ctx| {
        let visible = Visible::for_test(0..1, Some(INSERT));
        PendingUnderline.decorate(ctx, doc, &visible, &mut sink);
    });
    sink.range_highlights().iter().map(|it| (it.range.start, it.range.end)).collect()
}

#[test]
fn an_abbreviation_is_underlined_only_in_the_window_it_was_typed_in() {
    assert_eq!(underlined_in(WINDOW), [(0, 3)]);
    assert!(underlined_in(WindowId::new(2)).is_empty());
}
