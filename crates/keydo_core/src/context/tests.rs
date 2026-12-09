use std::sync::Arc;

use parking_lot::Mutex;
use ratatui::buffer::Buffer as TuiBuffer;
use ratatui::layout::Rect;

use crate::action::ActionRequest;
use crate::buffer::core::Buffer;
use crate::config::EditorConfig;
use crate::context::Ctx;
use crate::context::CtxMut;
use crate::context::InWindow;
use crate::context::Of;
use crate::dispatch::DispatchMessage;
use crate::dispatch::DispatchSink;
use crate::event::KeydoEvent;
use crate::plugin::PluginResult;
use crate::test::runtime;
use crate::test::runtime::Stage;
use crate::tui::widget::DockPosition;
use crate::tui::widget::RenderOnly;
use crate::tui::widget::Renderable;
use crate::window::WindowId;

/// Keeps the window each event and action was sent to.
#[derive(Default)]
struct Sent(Mutex<Vec<Option<WindowId>>>);

impl DispatchSink for Sent {
    fn dispatch(&self, message: DispatchMessage) {
        let to = match message {
            DispatchMessage::Event(event) => event.window(),
            DispatchMessage::Action { window_id, .. } => Some(window_id),
            _ => return,
        };
        self.0.lock().push(to);
    }
}

struct Poked;

impl KeydoEvent for Poked {
    type Payload = ();
    type Scope = InWindow;
}

/// Counts the pokes it hears.
#[derive(Default)]
struct Ear(usize);

impl Renderable for Ear {
    type Mount = RenderOnly;

    fn render(&self, _: Rect, _: &mut TuiBuffer, _: Ctx<'_, Of<Self>>) {}
}

impl Ear {
    fn hear(&mut self, _: &(), _: &mut CtxMut<'_, Of<Self>>) -> PluginResult {
        self.0 += 1;
        Ok(())
    }
}

/// A settled stage, with what settling it sent forgotten.
fn stage(sent: &Arc<Sent>) -> Stage {
    let text = Buffer::builder().scratch("context").build().expect("buffer");
    let sink = Arc::clone(sent) as Arc<dyn DispatchSink>;
    let mut stage = Stage::new(runtime::env(EditorConfig::default()), text, sink);
    stage.settle();
    sent.0.lock().clear();
    stage
}

#[test]
fn a_window_event_sent_here_goes_to_the_calls_window() {
    let sent = Arc::new(Sent::default());
    let mut stage = stage(&sent);

    let here = stage.handle(|ctx| {
        ctx.dispatch_here::<Poked>(());
        ctx.window_id()
    });

    assert_eq!(*sent.0.lock(), [Some(here)]);
}

#[test]
fn a_command_line_that_names_nothing_sends_nothing() {
    let sent = Arc::new(Sent::default());
    let mut stage = stage(&sent);

    stage.handle(|ctx| ctx.dispatch_action_here(ActionRequest::command_line(""))).expect("ok");

    assert!(sent.0.lock().is_empty());
}

#[test]
fn narrowing_to_the_runtime_still_finds_the_calls_window() {
    let sent = Arc::new(Sent::default());
    let mut stage = stage(&sent);

    let found = stage.handle(|ctx| {
        let here = ctx.window_id();
        ctx.global_mut().window_by_id(here).map(|window| window.window_id()) == Some(here)
    });

    assert!(found);
}

#[test]
fn a_listener_taken_off_hears_nothing_more() {
    let sent = Arc::new(Sent::default());
    let mut stage = stage(&sent);
    let ear = stage.handle(|ctx| {
        let ear = ctx.add_docked_render_only(Ear::default(), DockPosition::Bottom, 1, 0);
        ctx.on::<Poked>().target(ear).call(Ear::hear);
        ear
    });
    assert!(stage.tell::<Poked>(()), "it hears while listening");

    stage.handle(|ctx| ctx.off::<Poked>(ear));

    assert!(!stage.tell::<Poked>(()), "nothing hears once it is off");
    assert_eq!(stage.read_only(|ctx| ctx.read(ear).map(|ear| ear.0)), Some(1));
}
