use std::any::Any;
use std::any::TypeId;
use std::path::PathBuf;
use std::sync::Arc;

use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::BufferSource;
use keydo_core::config::EditorConfig;
use keydo_core::live_config::LiveConfigWriter;
use keydo_core::test::runtime;
use keydo_core::test::runtime::NoopDispatchSink;
use keydo_core::test::runtime::Stage;
use keydo_core::tui::widget::CurrentWidget;
use keydo_core::tui::widget::WidgetInfo;
use keydo_picker::PickerRow;
use ropey::Rope;

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
struct File;

impl PickerItem for File {
    fn filter_text(&self) -> String {
        String::new()
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct Fixture {
    stage: Stage,
    writer: LiveConfigWriter,
    preview: GitDiffPreview<File>,
    requests: Receiver<Request>,
}

impl Fixture {
    fn new() -> Self {
        let (env, writer) = runtime::env_and_writer(EditorConfig::default());
        let buffer = Buffer::from_rope_with_source(
            BufferSource::Memory { name: "diff".into() },
            Rope::from_str("text\n"),
            None,
        );
        let stage = Stage::new(env, buffer, Arc::new(NoopDispatchSink));
        let target = |_: &File| {
            Some(DiffTarget { path: PathBuf::from("a.rs"), base: DiffBase::Head, focus: None })
        };
        let (preview, requests) = GitDiffPreview::detached(Box::new(target));
        Self { stage, writer, preview, requests }
    }

    /// The generation of the newest request, or `None` when nothing was asked.
    fn asked(&self) -> Option<u64> {
        self.requests.try_iter().last().map(|request| request.generation)
    }

    /// Answers `generation` with a diff prepared at `revision`, as the worker would.
    fn answer(&mut self, generation: u64, revision: u64) {
        let prepared = Prepared {
            rows: vec![PreparedRow::Separator],
            old_width: 1,
            new_width: 1,
            title: "a.rs".into(),
            revision,
        };
        self.preview.shared.lock().latest =
            Some(PreviewResult { generation, prepared: Some(prepared) });
        self.stage.handle(|ctx| self.preview.apply_update(ctx));
    }

    /// Stores the config as it is, as any setting change would.
    fn change_a_setting(&mut self) {
        let snapshot = self.stage.env().live_config.load();
        self.writer.store(Arc::clone(&snapshot.config), Arc::clone(&snapshot.runtime));
    }

    fn settle(&mut self) {
        let current = CurrentWidgetContext::new(CurrentWidget::RenderOnly(WidgetInfo::new(
            0,
            TypeId::of::<GitDiffPreview<File>>(),
        )));
        self.stage.handle(|ctx| self.preview.settle(ctx, current));
    }
}

#[test]
fn a_diff_behind_the_config_is_asked_for_again_once() {
    let mut fixture = Fixture::new();
    fixture.preview.update_selected_item(Some(File), "");
    let first = fixture.asked().expect("asked");
    fixture.answer(first, 0);

    fixture.change_a_setting();
    fixture.settle();
    fixture.settle();

    let again = fixture.asked().expect("asked again");
    let restyling = matches!(fixture.preview.state, PreviewState::Restyling { generation, .. } if generation == again);
    assert!(restyling, "draws the old rows while it waits");
    assert_eq!(fixture.asked(), None, "a second settle asks nothing");
}

#[test]
fn a_diff_up_to_date_is_not_asked_for() {
    let mut fixture = Fixture::new();
    fixture.preview.update_selected_item(Some(File), "");
    let first = fixture.asked().expect("asked");
    fixture.answer(first, 0);

    fixture.settle();

    assert_eq!(fixture.asked(), None);
    assert!(matches!(fixture.preview.state, PreviewState::Ready(_)));
}

#[test]
fn a_change_while_restyling_is_caught_up_once_the_answer_lands() {
    let mut fixture = Fixture::new();
    fixture.preview.update_selected_item(Some(File), "");
    let first = fixture.asked().expect("asked");
    fixture.answer(first, 0);
    fixture.change_a_setting();
    fixture.settle();
    let restyling = fixture.asked().expect("asked again");

    fixture.change_a_setting();
    fixture.settle();
    assert_eq!(fixture.asked(), None, "waits for the answer in flight");
    fixture.answer(restyling, 1);
    fixture.settle();

    assert!(fixture.asked().is_some(), "the answer is behind the second change");
}
