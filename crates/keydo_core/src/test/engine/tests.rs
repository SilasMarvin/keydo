use keydo_types::BufferId;
use ropey::Rope;

use super::*;
use crate::buffer::core::BufferSource;
use crate::buffer::events::BufferFocused;
use crate::buffer::events::BufferUnfocused;
use crate::plugin::registrar::PluginRegistrar;
use crate::selection::Selection;
use crate::transaction::Transaction;
use crate::tui::widget::editor::Editor;
use crate::window::WindowClosed;

#[test]
fn a_settle_follows_an_edit_no_window_made_before_the_widgets_settle() {
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "stage".into() },
        Rope::from_str("abc\n"),
        None,
    );
    let recorder = Arc::new(Recorder::default());
    let mut stage = Stage::new(env(EditorConfig::default()), buffer, recorder.clone());
    let text = stage.env().buffers().get_from_handle(stage.buffer());
    {
        let mut text = text.write();
        let change = Transaction::change(&text.rope, [(0, 0, Some("xx".into()))].into_iter());
        let epoch = text.history.mutation_epoch();
        let configured = stage.env().live_config.load();
        let loader = configured.runtime.languages();
        text.apply(change.changes(), epoch, loader).expect("applies");
    }

    stage.settle();

    let selection = stage
        .handle(|ctx| ctx.read_main::<Editor>().map(|editor| editor.document.selection().clone()));
    assert_eq!(selection, Some(Selection::point(2)), "moved past the text put before it");
    let announced = recorder.take().iter().filter(|event| event.payload.is::<BufferEdit>()).count();
    assert_eq!(announced, 1, "and announced as the runner announces it");
}

/// Records the window each focus change reached it in.
#[derive(Default)]
struct FocusWatcher {
    heard: Vec<(&'static str, BufferId, WindowId)>,
}

impl Plugin for FocusWatcher {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.on::<BufferFocused>().call(|watcher, buffer, ctx| {
            watcher.heard.push(("focused", *buffer, ctx.window_id()));
            Ok(())
        });
        registrar.on::<BufferUnfocused>().call(|watcher, buffer, ctx| {
            watcher.heard.push(("unfocused", *buffer, ctx.window_id()));
            Ok(())
        });
        Ok(())
    }
}

#[test]
fn showing_another_buffer_tells_that_windows_handlers_which_left_and_which_came() {
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "first".into() },
        Rope::from_str("one\n"),
        None,
    );
    let recorder = Arc::new(Recorder::default());
    let mut stage = Stage::new(env(EditorConfig::default()), buffer, recorder.clone());
    let mut watcher = Plugged::new(FocusWatcher::default(), stage.env_mut());
    let first = stage.buffer().id();
    let second = stage.env().buffers().insert(Buffer::from_rope_with_source(
        BufferSource::Memory { name: "second".into() },
        Rope::from_str("two\n"),
        None,
    ));
    let second_id = second.id();
    recorder.take();

    stage.handle(|ctx| ctx.set_active_buffer(second));
    for event in recorder.take() {
        if event.is::<BufferFocused>() || event.is::<BufferUnfocused>() {
            stage.deliver_event(&mut watcher, event);
        }
    }

    let window = stage.window().id();
    assert_eq!(
        watcher.plugin().heard,
        [("unfocused", first, window), ("focused", second_id, window)]
    );
}

#[test]
fn taking_one_kind_of_event_leaves_the_others() {
    let recorder = Arc::new(Recorder::default());
    let bus = DispatchBus::new(recorder.clone());
    let (first, second) = (WindowId::new(1), WindowId::new(2));
    bus.dispatch_event::<WindowClosed>(first);
    let change = ModifiedChange::new(BufferId::new(3), true);
    bus.dispatch_event::<BufferModifiedChanged>(change);
    bus.dispatch_event::<WindowClosed>(second);

    assert_eq!(recorder.take_events::<WindowClosed>(), [first, second]);
    let left = recorder.take();
    assert_eq!(left.len(), 1);
    assert!(left[0].is::<BufferModifiedChanged>());
}
