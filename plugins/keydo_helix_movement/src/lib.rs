//! Helix-style modal movement for the keydo editor.
//!
//! This plugin provides:
//! - `EditorNormal` and `EditorInsert` modes for the editor widget.
//! - Widget actions wrapping the editor's built-in movements.
//! - A default keymap layer with helix-style bindings (overridable by higher-priority user layers).
//! - [`HelixMovementFactory`], the `EditorMovement` provider that handles insert-mode text input
//!   and per-mode cursor styles.
//!
//! Install it by setting `GlobalConfig::editor_movement` to
//! `Arc::new(HelixMovementFactory)` and adding [`HelixMovementPlugin`] to the
//! builder.

use keydo_core::input::TextInputMapper;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::keymap::LayerId;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::mode::register_mode;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::tracing;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::cursor::CursorStyle;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::movement::EditorInputContext;
use keydo_core::tui::widget::editor::movement::EditorMovement;
use keydo_core::tui::widget::editor::movement::EditorMovementFactory;
use keydo_core::tui::widget::editor::movement::EditorView;
use keydo_core::tui::widget::editor::movement::MovementOutcome;

pub mod actions;

/// Priority of the default keymap layer. Low so user layers override it.
pub const DEFAULT_LAYER_PRIORITY: i32 = 0;

pub struct EditorNormal;

register_mode! {
    EditorNormal {
        const ID: &'static str = "keydo_helix_movement.editor.normal";
        const TITLE: &'static str = "Normal";
        const DESCRIPTION: &'static str = "Navigate and manipulate selections.";
        type Widget = Editor;
    }
}

pub struct EditorInsert;

register_mode! {
    EditorInsert {
        const ID: &'static str = "keydo_helix_movement.editor.insert";
        const TITLE: &'static str = "Insert";
        const DESCRIPTION: &'static str = "Insert text at the cursor.";
        type Widget = Editor;
    }
}

pub struct HelixMovementFactory;

impl EditorMovementFactory for HelixMovementFactory {
    fn create(&self) -> Box<dyn EditorMovement> {
        Box::new(HelixMovement::default())
    }

    fn default_mode(&self) -> ModeId {
        EditorNormal::ID.into()
    }
}

pub struct HelixMovement {
    mapper: TextInputMapper,
}

impl Default for HelixMovement {
    fn default() -> Self {
        Self { mapper: TextInputMapper::default() }
    }
}

impl EditorMovement for HelixMovement {
    fn handle_input(
        &mut self,
        input: &TerminalInput,
        view: EditorView<'_>,
        ctx: &EditorInputContext<'_>,
    ) -> Option<MovementOutcome> {
        // Commands are dispatched through mode-scoped keymap bindings before
        // input reaches this handler; only insert-mode text input is left.
        if ctx.mode() != EditorInsert::ID.into() {
            return None;
        }

        let intent = self.mapper.map(input)?;
        let txn =
            intent.to_transaction(view.rope, view.selection, (&ctx.config().editor).into())?;
        Some(MovementOutcome::Edit(txn))
    }

    fn cursor_style(&self, mode: &ModeId) -> CursorStyle {
        if *mode == EditorInsert::ID.into() { CursorStyle::Bar } else { CursorStyle::Block }
    }
}

pub struct HelixMovementPlugin;

impl Plugin for HelixMovementPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        // The movement factory lives in GlobalConfig, which is frozen before
        // plugins load; warn if the user forgot to install it.
        let default_mode = registrar.config().editor_movement.default_mode();
        if default_mode != EditorNormal::ID.into() {
            tracing::warn!(
                %default_mode,
                "HelixMovementPlugin is loaded but GlobalConfig::editor_movement is not \
                 HelixMovementFactory; insert mode will not work as expected",
            );
        }

        install_default_keymap(registrar.keymaps_mut());
        Ok(())
    }
}

/// Install the default helix-style keymap layer. Called from
/// [`HelixMovementPlugin::setup`]; exposed so configs can re-run it on a
/// custom registry if needed.
pub fn install_default_keymap(keymaps: &mut KeymapRegistry) {
    use actions::*;

    let layer =
        keymaps.push_layer(LayerId::new("keydo_helix_movement.defaults"), DEFAULT_LAYER_PRIORITY);

    // Movement: chars and lines.
    layer.bind::<EditorNormal>().action::<MoveCharLeft>().keys("h");
    layer.bind::<EditorNormal>().action::<MoveCharLeft>().keys("Left");
    layer.bind::<EditorNormal>().action::<MoveCharRight>().keys("l");
    layer.bind::<EditorNormal>().action::<MoveCharRight>().keys("Right");
    layer.bind::<EditorNormal>().action::<MoveLineUp>().keys("k");
    layer.bind::<EditorNormal>().action::<MoveLineUp>().keys("Up");
    layer.bind::<EditorNormal>().action::<MoveLineDown>().keys("j");
    layer.bind::<EditorNormal>().action::<MoveLineDown>().keys("Down");

    // Movement: words.
    layer.bind::<EditorNormal>().action::<MoveNextWordStart>().keys("w");
    layer.bind::<EditorNormal>().action::<MovePrevWordStart>().keys("b");
    layer.bind::<EditorNormal>().action::<MoveNextWordEnd>().keys("e");
    layer.bind::<EditorNormal>().action::<MoveNextLongWordStart>().keys("W");
    layer.bind::<EditorNormal>().action::<MovePrevLongWordStart>().keys("B");
    layer.bind::<EditorNormal>().action::<MoveNextLongWordEnd>().keys("E");

    // Goto: lines and the document.
    layer.bind::<EditorNormal>().action::<MoveLineStart>().keys("g h");
    layer.bind::<EditorNormal>().action::<MoveLineStart>().keys("Home");
    layer.bind::<EditorNormal>().action::<MoveLineEnd>().keys("g l");
    layer.bind::<EditorNormal>().action::<MoveLineEnd>().keys("End");
    layer.bind::<EditorNormal>().action::<MoveFirstNonWhitespace>().keys("g s");
    layer.bind::<EditorNormal>().action::<GotoFileStart>().keys("g g");
    layer.bind::<EditorNormal>().action::<GotoFileEnd>().keys("g e");

    // Movement: pages.
    layer.bind::<EditorNormal>().action::<HalfPageUp>().keys("Ctrl+u");
    layer.bind::<EditorNormal>().action::<HalfPageDown>().keys("Ctrl+d");

    // Selection manipulation.
    layer.bind::<EditorNormal>().action::<ExtendLineBelow>().keys("x");
    layer.bind::<EditorNormal>().action::<CollapseSelection>().keys(";");

    // Edits.
    layer.bind::<EditorNormal>().action::<DeleteSelection>().keys("d");

    // Mode changes.
    layer.bind::<EditorNormal>().action::<InsertBefore>().keys("i");
    layer.bind::<EditorNormal>().action::<InsertAfter>().keys("a");
    layer.bind::<EditorNormal>().action::<OpenBelow>().keys("o");
    layer.bind::<EditorNormal>().action::<OpenAbove>().keys("O");
    layer.bind::<EditorInsert>().action::<ExitInsertMode>().keys("Esc");

    // Arrow movement stays available while inserting.
    layer.bind::<EditorInsert>().action::<MoveCharLeft>().keys("Left");
    layer.bind::<EditorInsert>().action::<MoveCharRight>().keys("Right");
    layer.bind::<EditorInsert>().action::<MoveLineUp>().keys("Up");
    layer.bind::<EditorInsert>().action::<MoveLineDown>().keys("Down");
}
