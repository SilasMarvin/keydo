use std::sync::Arc;
use std::sync::Mutex;

use keydo_core::buffer::core::Buffer as TextBuffer;
use keydo_core::config::EditorConfig;
use keydo_core::dispatch::DispatchBus;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use keydo_core::test::engine;
use keydo_core::test::engine::NoopDispatchSink;
use keydo_core::test::engine::Stage;
use keydo_core::window::handle::Handle;
use keydo_types::BufferId;
use keydo_types::WindowId;
use ropey::Rope;
use serde_json::json;

use super::*;
use crate::tests::sync::Serving;

const BUFFER: BufferId = BufferId::new(7);

/// Keeps every message a handler put on the bus.
#[derive(Default)]
struct Recorder {
    messages: Mutex<Vec<DispatchMessage>>,
}

impl DispatchSink for Recorder {
    fn dispatch(&self, message: DispatchMessage) {
        self.messages.lock().expect("an unpoisoned recorder").push(message);
    }
}

/// A stage whose dispatches `recorder` keeps.
fn stage(recorder: &Arc<Recorder>) -> Stage {
    let env = engine::env(EditorConfig::default());
    let text = TextBuffer::builder()
        .from_rope("rename", Rope::from_str("let compute = 1;\n"))
        .build()
        .expect("buffer");
    Stage::new(env, text, Arc::clone(recorder) as Arc<dyn DispatchSink>)
}

/// Mounts `prompt` in `stage`'s window, the way the rename action does.
fn mounted(stage: &mut Stage, prompt: RenamePrompt) -> Handle<RenamePrompt> {
    stage.handle(|ctx| ctx.add_floating_focus::<RenameMode>(prompt, PROMPT_Z))
}

fn open_prompts(stage: &Stage) -> usize {
    stage.read_only(|ctx| ctx.read_all::<RenamePrompt>().count())
}

/// Every rename asked of `window`, in order.
fn renames(recorder: &Recorder, window: WindowId) -> Vec<RenameArgs> {
    recorder
        .messages
        .lock()
        .expect("an unpoisoned recorder")
        .iter()
        .filter_map(|message| match message {
            DispatchMessage::Action { window_id, invocation } if *window_id == window => {
                invocation.params_of::<RequestRename>()
            }
            _ => None,
        })
        .map(|asked| RenameArgs::clone(&asked))
        .collect()
}

fn prompt(current: &str) -> RenamePrompt {
    RenamePrompt::new(
        Origin { buffer_id: BUFFER, source_generation: 2, epoch: 3 },
        Position { line: 3, character: 5 },
        current.to_string(),
    )
}

#[test]
fn a_rename_with_one_unreadable_edit_applies_none_and_says_why() {
    let recorder = Arc::new(Recorder::default());
    let dispatch = DispatchBus::new(Arc::clone(&recorder) as Arc<dyn DispatchSink>);
    let good = json!({
        "range": {
            "start": { "line": 0, "character": 0 },
            "end": { "line": 0, "character": 1 },
        },
        "newText": "calculate",
    });
    let result = json!({
        "changes": { "file:///w/a.rs": [good.clone(), { "range": 7, "newText": "x" }, good] }
    });

    deliver(
        &dispatch,
        Origin { buffer_id: BufferId::new(1), source_generation: 0, epoch: 0 },
        result,
    );

    let messages = recorder.messages.lock().expect("an unpoisoned recorder");
    let [DispatchMessage::Event(event)] = messages.as_slice() else {
        panic!("expected one message, got {messages:?}");
    };
    let notification = event.payload::<UserNotification>().expect("a notification");
    assert_eq!(
        notification.message,
        "Could not rename: The server sent a workspace edit Keydo could not read"
    );
}

#[test]
fn a_typed_name_is_sent_to_the_server() {
    let mut prompt = prompt("compute");
    prompt.input.set_text("calculate");
    let recorder = Arc::new(Recorder::default());
    let mut stage = stage(&recorder);
    let prompt = mounted(&mut stage, prompt);

    stage.act_on(prompt, |prompt, ctx| prompt.commit(&(), ctx)).expect("committed");

    assert_eq!(open_prompts(&stage), 0, "the prompt closed");
    let [asked] = renames(&recorder, stage.window().id()).try_into().expect("one rename");
    assert_eq!(asked.new_name, "calculate");
    assert_eq!(asked.origin, Origin { buffer_id: BUFFER, source_generation: 2, epoch: 3 });
    assert_eq!((asked.line, asked.character), (3, 5), "where the prompt was opened");
}

#[test]
fn a_rename_prompt_expires_even_when_the_buffer_returns_to_the_old_path() {
    let mut serving = Serving::new("fn main() {}\n");
    let origin = serving.stage.read_only(Origin::active).unwrap();
    let args =
        ClapParams::new(RenameArgs { origin, line: 0, character: 3, new_name: "run".into() });
    for name in ["other.rs", "main.rs"] {
        let path = serving.server.root.join(name);
        engine::retarget(serving.stage.env().buffers(), &[(origin.buffer_id, path)]);
    }
    let plugin = serving.plugged.plugin();
    let result = serving.stage.handle(|ctx| plugin.request_rename(&args, ctx));
    assert!(result.is_err());
}

#[test]
fn the_name_the_symbol_already_has_is_not_a_rename() {
    let recorder = Arc::new(Recorder::default());
    let mut stage = stage(&recorder);
    let prompt = mounted(&mut stage, prompt("compute"));

    stage.act_on(prompt, |prompt, ctx| prompt.commit(&(), ctx)).expect("committed");

    assert_eq!(open_prompts(&stage), 0, "the prompt closed");
    assert!(
        renames(&recorder, stage.window().id()).is_empty(),
        "the prompt opens on the current name"
    );
}

#[test]
fn an_empty_name_is_not_a_rename() {
    let mut prompt = prompt("compute");
    prompt.input.set_text("");
    let recorder = Arc::new(Recorder::default());
    let mut stage = stage(&recorder);
    let prompt = mounted(&mut stage, prompt);

    stage.act_on(prompt, |prompt, ctx| prompt.commit(&(), ctx)).expect("committed");

    assert_eq!(open_prompts(&stage), 0, "the prompt closed");
    assert!(
        renames(&recorder, stage.window().id()).is_empty(),
        "nothing typed is nothing to rename to"
    );
}

#[test]
fn the_prompt_is_drawn_in_the_popup_frame_with_its_text_inside_the_padding() {
    let text = TextBuffer::builder()
        .from_rope("rename", Rope::from_str("let compute = 1;\n"))
        .build()
        .expect("buffer");
    let env = engine::env(EditorConfig::default());
    let mut stage = Stage::new(env, text, Arc::new(NoopDispatchSink));
    mounted(&mut stage, prompt("compute"));

    let rows = stage.draw();

    let top = rows.iter().position(|row| row.contains("╭ Rename to ")).expect("the frame");
    assert!(rows[top + 1].contains("│ compute"), "padded inside the border: {:?}", rows[top + 1]);
    assert!(rows[top + 2].contains("╰"), "one row of text");
}

#[test]
fn the_prompt_sits_in_the_middle_of_the_window() {
    let full = Rect { x: 0, y: 0, width: 120, height: 40 };

    let area = centered(full);

    assert_eq!(area.width, WIDTH);
    assert_eq!(area.height, HEIGHT);
    // Balanced margins, to within the cell an odd remainder cannot split.
    assert_eq!(area.x, full.width - (area.x + area.width), "centred across");
    assert!(
        (area.y as i32 - (full.height - (area.y + area.height)) as i32).abs() <= 1,
        "centred down: {} above, {} below",
        area.y,
        full.height - (area.y + area.height)
    );
}

#[test]
fn a_narrow_window_shrinks_the_prompt_rather_than_overflowing() {
    let cramped = Rect { x: 0, y: 0, width: 20, height: 2 };

    let area = centered(cramped);

    assert!(area.x + area.width <= cramped.width);
    assert!(area.y + area.height <= cramped.height);
}
