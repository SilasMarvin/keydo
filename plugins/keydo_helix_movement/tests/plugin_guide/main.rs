//! Compiles and tests the example in `docs/guides/plugins.md`, and checks that the guide shows it.

mod todo_count;

use std::path::Path;
use std::sync::Arc;

use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_core::config::GlobalConfig;
use keydo_core::keymap::LayerId;
use keydo_core::test::runtime::RecordingMultiplexer;
use keydo_core_actions::CoreActionsPlugin;
use keydo_helix_movement::EditorNormal;
use keydo_helix_movement::HelixMovementFactory;
use keydo_helix_movement::HelixMovementPlugin;
use keydo_jump_list::JumpListPlugin;
use keydo_lsp::LspPlugin;

#[test]
fn the_guide_shows_the_example() {
    let guide = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/guides/plugins.md");
    let guide = std::fs::read_to_string(guide).expect("the guide is in the repository");
    let (plugin, tests) =
        include_str!("todo_count.rs").split_once("\n#[cfg(test)]").expect("the example has tests");

    assert!(guide.contains(plugin), "the plugin in the guide differs from todo_count.rs");
    assert!(guide.contains(tests), "the test in the guide differs from todo_count.rs");
}

#[test]
fn an_editor_builds_with_the_example() {
    let config = GlobalConfig::new(
        Arc::new(HelixMovementFactory),
        Arc::new(RecordingMultiplexer::default()),
    );
    let mut builder = Keydo::builder(config, LoggingConfig::from_env())
        .add_plugin(HelixMovementPlugin)
        .and_then(|builder| builder.add_plugin(LspPlugin::new()))
        .and_then(|builder| builder.add_plugin(JumpListPlugin))
        .and_then(|builder| builder.add_plugin(CoreActionsPlugin::new()))
        .and_then(|builder| builder.add_plugin(todo_count::TodoCountPlugin))
        .expect("the plugins register");
    let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);
    layer.bind::<EditorNormal>().action::<todo_count::CountTodos>().keys("Leader T");

    builder.build().expect("the editor builds");
}
