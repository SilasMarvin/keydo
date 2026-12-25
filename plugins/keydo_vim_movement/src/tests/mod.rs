mod cases;
mod differences;
mod editing;
mod neovim;
mod repeating;

use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::panic::AssertUnwindSafe;
use std::panic::catch_unwind;
use std::sync::Arc;
use std::thread;

use keydo_buffer_search::BufferSearchPlugin;
use keydo_core::action::ActionId;
use keydo_core::buffer::core::Buffer;
use keydo_core::config::EditorConfig;
use keydo_core::context::RuntimeEnv;
use keydo_core::context::RuntimeParts;
use keydo_core::extensions::GlobalExtensions;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::mode::ModeId;
use keydo_core::selection::Selection;
use keydo_core::test::runtime;
use keydo_core::test::runtime::Recorder;
use keydo_core::test::runtime::Stage;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::ModeChanged;
use ropey::Rope;

use crate::EditorInsert;
use crate::VimMovementFactory;
use crate::VimMovementPlugin;
use crate::actions::DropSearch;
use crate::actions::GotoSearchedMatch;
use crate::edit::session::finish_insert;
use crate::install_default_keymap;
use crate::register::Yanked;
use crate::state::SharedState;
use crate::tests::cases::Case;
use crate::tests::differences::known_difference;
use crate::tests::neovim::Outcome;
use crate::tests::neovim::Recording;

/// A runtime with the default keys, whose parts [`stage`] shares, as its actions are slow to
/// index.
fn runtime(editor: EditorConfig) -> RuntimeEnv {
    let mut keymaps = KeymapRegistry::new();
    install_default_keymap(keymaps.default_keys::<VimMovementPlugin>());
    keydo_buffer_search::install_default_keymap(keymaps.default_keys::<BufferSearchPlugin>());
    runtime::env_with_movement(editor, Arc::new(VimMovementFactory), keymaps)
}

/// A window, and what it dispatched.
struct Recorded {
    stage: Stage,
    sent: Arc<Recorder>,
}

/// A window on `text` with nothing left in it, or in the registers, from another.
fn stage(shared: &RuntimeEnv, text: &str, cursor: usize) -> Recorded {
    let buffer = Buffer::builder().from_rope("shown", Rope::from(text)).build();
    stage_of(shared, buffer.expect("a buffer"), cursor)
}

fn stage_of(shared: &RuntimeEnv, buffer: Buffer, cursor: usize) -> Recorded {
    let env = RuntimeEnv::new(RuntimeParts {
        buffers: Arc::default(),
        live_config: shared.live_config().clone(),
        actions: Arc::clone(shared.actions()),
        keymaps: Arc::clone(shared.keymaps()),
        render: Arc::clone(shared.render()),
        globals: GlobalExtensions::new(),
        server_snapshot: shared.server_snapshot().clone(),
        watcher: shared.watcher().clone(),
        cwd: shared.cwd().to_owned(),
    });
    let sent = Arc::new(Recorder::default());
    let mut stage = Stage::new(env, buffer, sent.clone());
    stage.act(|editor: &mut Editor, ctx| {
        editor.set_selection(Selection::point(cursor));
        // What the script starts Neovim with.
        crate::state::shared(ctx, |state| {
            let yanked =
                Yanked { values: vec!["reg".to_owned()], linewise: false, blockwise: false };
            state.registers.yank(None, yanked);
        });
    });
    Recorded { stage, sent }
}

/// Presses `keys`, running what the search prompt sends the editor, and what follows leaving
/// insert mode, as the server would.
fn press(stage: &mut Recorded, keys: &str) {
    for key in keys.split(' ') {
        stage.stage.press(key);
        let insert = ModeId::of::<EditorInsert>();
        if stage.sent.take_events::<ModeChanged>().iter().any(|change| change.from == insert) {
            stage.stage.act(finish_insert);
        }
        for action in stage.sent.take_actions() {
            let action = action.action();
            stage.stage.act(|editor: &mut Editor, ctx| {
                if action == ActionId::of::<GotoSearchedMatch>() {
                    crate::search::go_to_match(editor, ctx);
                } else if action == ActionId::of::<DropSearch>() {
                    crate::engine::cancel(ctx);
                }
            });
        }
    }
}

fn outcome(stage: &mut Stage) -> Outcome {
    let (text, line, column) = stage.act(|editor: &mut Editor, ctx| {
        let carets = crate::carets::carets(editor, ctx);
        let cursor = carets.all[carets.primary].cursor;
        let buffer = editor.document().buffer().read();
        let rope = buffer.rope();
        let line = rope.char_to_line(cursor);
        (rope.to_string(), line, cursor - rope.line_to_char(line))
    });
    let register = stage
        .handle(|ctx| {
            let globals = ctx.read_global_extensions()?;
            Some(globals.get::<SharedState>()?.registers.get(None)?.text())
        })
        .unwrap_or_default();
    // Neovim's lines have no terminator after the last.
    let text = text.strip_suffix('\n').unwrap_or(&text).to_owned();
    Outcome { text, line, column, register }
}

/// What each step of `case` leaves behind here.
fn play(shared: &RuntimeEnv, case: &Case) -> Vec<Outcome> {
    let rope = Rope::from(case.text.as_str());
    let mut stage = stage(shared, &case.text, rope.line_to_char(case.line) + case.column);
    let mut outcomes = Vec::new();
    for keys in &case.keys {
        press(&mut stage, keys);
        outcomes.push(outcome(&mut stage.stage));
    }
    outcomes
}

/// How a case can go differently here.
enum Difference {
    /// For a reason in `differences`.
    Known(&'static str),
    Unexplained(String),
}

/// How `case` goes differently here, or `None` when it does not.
fn difference(shared: &RuntimeEnv, case: &Case, expected: &[Outcome]) -> Option<Difference> {
    let Ok(outcomes) = catch_unwind(AssertUnwindSafe(|| play(shared, case))) else {
        return Some(Difference::Unexplained(format!("{case}\n  panicked")));
    };
    let steps = case.keys.iter().zip(outcomes.iter().zip(expected));
    let mut steps = steps.enumerate();
    let (step, (keys, (ours, neovims))) =
        steps.find(|(_, (_, (ours, neovims)))| ours != neovims)?;
    // Past a known difference the two are no longer doing the same thing.
    let texts = std::iter::once(case.text.trim_end_matches('\n'))
        .chain(expected.iter().map(|outcome| outcome.text.as_str()));
    let changed_nothing = texts.clone().zip(texts.skip(1)).take(step).any(|(a, b)| a == b);
    // Neovim's undo steps include the changes that changed nothing.
    let undoes_nothing = (keys.contains('u') || keys.contains("Ctrl+r")) && changed_nothing;
    if undoes_nothing {
        return Some(Difference::Known("undoing a change that changed nothing"));
    }
    if let Some(reason) = known_difference(&case.keys[..step], keys, ours, neovims) {
        return Some(Difference::Known(reason));
    }
    Some(Difference::Unexplained(format!(
        "{case}\n  step {step} `{keys}`\n    neovim {neovims:?}\n    keydo  {ours:?}"
    )))
}

/// Panics when more than `allowed` cases go differently here than in `recordings` without a
/// known reason, and prints them. Gives how many went differently for each known reason.
fn assert_same(recordings: &[Recording], allowed: usize) -> BTreeMap<&'static str, usize> {
    let shared = runtime(EditorConfig::default());
    let threads = thread::available_parallelism().map_or(1, NonZeroUsize::get);
    let share = recordings.len().div_ceil(threads).max(1);
    let play = |recordings: &[Recording]| -> Vec<Difference> {
        recordings.iter().filter_map(|it| difference(&shared, &it.case, &it.steps)).collect()
    };
    let all: Vec<_> = thread::scope(|scope| {
        let playing: Vec<_> = recordings
            .chunks(share)
            .map(|recordings| {
                let play = &play;
                scope.spawn(move || play(recordings))
            })
            .collect();
        playing.into_iter().flat_map(|share| share.join().expect("cases to play")).collect()
    });
    let (mut known, mut differences) = (BTreeMap::new(), Vec::new());
    for difference in all {
        match difference {
            Difference::Known(reason) => *known.entry(reason).or_default() += 1,
            Difference::Unexplained(difference) => differences.push(difference),
        }
    }
    let shown = differences.iter().take(100).cloned().collect::<Vec<_>>().join("\n");
    let summary =
        format!("{} of {} cases differ from Neovim:\n{shown}", differences.len(), recordings.len());
    assert!(differences.len() <= allowed, "{summary}");
    println!("{summary}");
    known
}
