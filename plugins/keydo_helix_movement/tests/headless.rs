//! Real keys through the real keymap, runner and plugin, via the in-process driver.

use std::sync::Arc;

use keydo::Keydo;
use keydo::LoggingConfig;
use keydo::testing::Headless;
use keydo_core::config::EditorConfig;
use keydo_core::config::GlobalConfig;
use keydo_core::config::ThemeConfig;
use keydo_core::keymap::default_leader_sequence;
use keydo_core::mode::Mode;
use keydo_core::multiplexer::CommandTemplate;
use keydo_core::multiplexer::MultiplexerConfig;
use keydo_helix_movement::EditorInsert;
use keydo_helix_movement::EditorNormal;
use keydo_helix_movement::EditorSelect;
use keydo_helix_movement::HelixMovementFactory;
use keydo_helix_movement::HelixMovementPlugin;
use keydo_lsp::LspPlugin;

fn keydo() -> Keydo {
    let multiplexer = MultiplexerConfig::new(
        CommandTemplate { program: "bash", args: &["-c", "{script}"] },
        CommandTemplate { program: "bash", args: &["-c", "{script}"] },
    )
    .expect("multiplexer config");
    let config = GlobalConfig {
        editor_movement: Arc::new(HelixMovementFactory),
        editor: EditorConfig::default(),
        leader: default_leader_sequence(),
        multiplexer,
        theme: ThemeConfig::default(),
    };
    let mut builder = Keydo::builder(config, LoggingConfig::from_env());
    builder.add_plugin(HelixMovementPlugin).expect("movement plugin registers");
    builder.add_plugin(LspPlugin::new()).expect("language server registers");
    builder.build().expect("builder finalizes")
}

fn open(text: &str) -> Headless {
    Headless::open(keydo(), text, 80, 10).expect("headless editor opens")
}

fn cursor(headless: &Headless) -> usize {
    let editor = headless.editor().expect("main widget is an editor");
    let text = editor.document.buffer.read();
    editor.document.selection().primary().cursor(text.rope.slice(..))
}

fn text(headless: &Headless) -> String {
    headless.editor().expect("main widget is an editor").document.buffer.read().rope.to_string()
}

#[test]
fn a_bound_key_runs_its_action() {
    let mut headless = open("hello world\n");
    headless.press("l").unwrap();
    assert_eq!(cursor(&headless), 1);
}

#[test]
fn a_count_reaches_the_action() {
    let mut headless = open("hello world\n");
    headless.press("3l").unwrap();
    assert_eq!(cursor(&headless), 3);
}

#[test]
fn a_key_claim_takes_the_next_key() {
    let mut headless = open("hello world\n");
    headless.press("fw").unwrap();
    assert_eq!(cursor(&headless), 6);
}

#[test]
fn mode_changes_and_insert_mode_text_input_go_through_the_plugin() {
    let mut headless = open("hello\n");
    assert_eq!(headless.mode(), EditorNormal::ID.into());

    headless.press("i").unwrap();
    assert_eq!(headless.mode(), EditorInsert::ID.into());

    headless.press("X<Esc>").unwrap();
    assert_eq!(text(&headless), "Xhello\n");
    assert_eq!(headless.mode(), EditorNormal::ID.into());
}

#[test]
fn select_mode_extends_instead_of_moving() {
    let mut headless = open("hello world\n");
    headless.press("vw").unwrap();
    assert_eq!(headless.mode(), EditorSelect::ID.into());
    let editor = headless.editor().unwrap();
    assert_eq!(editor.document.selection().primary().anchor, 0, "the anchor stays put");
}

#[test]
fn render_gives_viewport_motions_a_real_viewport() {
    let text: String = (0..30).map(|n| format!("line {n}\n")).collect();
    let mut headless = open(&text);
    let area = headless.editor().unwrap().document.state.last_area.expect("rendered once");
    // The width is less than 80: the language server plugin's diagnostic column takes one.
    assert_eq!(area.height, 10);

    headless.press("<C-d>").unwrap();
    let editor = headless.editor().unwrap();
    let line = editor.document.buffer.read().rope.char_to_line(cursor(&headless));
    assert_eq!(line, 5, "half of a 10-row viewport");
}

#[test]
fn staged_state_is_what_the_next_key_sees() {
    let mut headless = open("hello world\n");
    headless
        .with_editor_mut(|editor| {
            editor.set_selection(keydo_core::selection::Selection::point(6));
        })
        .unwrap();
    headless.press("l").unwrap();
    assert_eq!(cursor(&headless), 7);
}
