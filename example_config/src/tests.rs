use super::*;

/// Registration smoke test: builds the full plugin set and compiles keymaps. Catches
/// runtime-only failures — duplicate action IDs, a plugin action with no loaded owner,
/// a malformed key binding — that `cargo check` cannot.
#[test]
fn editor_builds_with_all_plugins() {
    build_editor().expect("all plugins register and keymaps compile without conflict");
}
