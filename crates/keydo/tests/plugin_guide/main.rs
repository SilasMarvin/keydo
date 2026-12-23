//! Compiles and tests the example in `docs/guides/plugins.md`, and checks that the guide shows it.

mod todo_count;

use std::path::Path;

#[test]
fn the_guide_shows_the_example() {
    let guide = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/guides/plugins.md");
    let guide = std::fs::read_to_string(guide).expect("the guide is in the repository");
    let (plugin, tests) =
        include_str!("todo_count.rs").split_once("\n#[cfg(test)]").expect("the example has tests");

    assert!(guide.contains(plugin), "the plugin in the guide differs from todo_count.rs");
    assert!(guide.contains(tests), "the test in the guide differs from todo_count.rs");
}
