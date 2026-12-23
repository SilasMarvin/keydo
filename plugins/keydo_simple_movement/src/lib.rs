//! Movement without modes: typing always inserts, Shift with a motion selects, and the usual keys
//! copy, cut, paste, undo and save.
//!
//! Give the editor [`SimpleMovementFactory`] and add [`SimpleMovementPlugin`] with the plugins it
//! requires. The keys are in [`install_default_keymap`], and any of them can be bound again in a
//! layer above.

use keydo_core::context::Ctx;
use keydo_core::context::InWindow;
use keydo_core::input::TextInputMapper;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::keymap::LayerId;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::register_mode;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::cursor::CursorStyle;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::movement::EditorMovement;
use keydo_core::tui::widget::editor::movement::EditorMovementFactory;
use keydo_core::tui::widget::editor::movement::EditorView;
use keydo_core::tui::widget::editor::movement::MovementOutcome;
use keydo_core_actions::CoreActionsPlugin;
use keydo_lsp::LspPlugin;

pub mod actions;
#[cfg(test)]
mod tests;

/// The one mode the editor is in.
pub struct Editing;

impl Mode for Editing {
    const ID: &'static str = "keydo_simple_movement.editing";
    const TITLE: &'static str = "Edit";
    const DESCRIPTION: &'static str = "Type, move and select without changing modes.";
    type Widget = Editor;
}

register_mode!(Editing);

pub struct SimpleMovementFactory;

impl EditorMovementFactory for SimpleMovementFactory {
    fn create(&self) -> Box<dyn EditorMovement> {
        Box::new(SimpleMovement::default())
    }

    fn default_mode(&self) -> ModeId {
        ModeId::of::<Editing>()
    }
}

#[derive(Default)]
pub struct SimpleMovement {
    mapper: TextInputMapper,
}

impl EditorMovement for SimpleMovement {
    fn handle_input(
        &mut self,
        input: &TerminalInput,
        view: EditorView<'_>,
        _mode: ModeId,
        _ctx: Ctx<'_, InWindow>,
    ) -> Option<MovementOutcome> {
        // Bound keys run their actions before input reaches here, so only text is left.
        let intent = self.mapper.map(input)?;
        let edit = view.replacing_selection().edit(&intent)?;
        Some(MovementOutcome::Edit(edit))
    }

    fn cursor_style(&self, _mode: &ModeId) -> CursorStyle {
        CursorStyle::Bar
    }

    fn cursor_between_chars(&self) -> bool {
        true
    }
}

/// Binds the keys of an editor without modes.
pub struct SimpleMovementPlugin;

impl Plugin for SimpleMovementPlugin {
    type Requires = (CoreActionsPlugin, LspPlugin);

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        let default_mode = registrar.config().editor_movement.default_mode();
        if default_mode != ModeId::of::<Editing>() {
            tracing::warn!(
                %default_mode,
                "SimpleMovementPlugin is loaded but GlobalConfig::editor_movement is not \
                 SimpleMovementFactory; its keys will do nothing",
            );
        }
        install_default_keymap(registrar.keymaps_mut());
        Ok(())
    }
}

/// The priority of the default keymap's layer; a layer above it wins.
pub const DEFAULT_LAYER_PRIORITY: i32 = 0;

/// Binds the default keys. [`SimpleMovementPlugin`] calls it.
pub fn install_default_keymap(keymaps: &mut KeymapRegistry) {
    use actions::*;
    use keydo_core_actions::Redo;
    use keydo_core_actions::SaveBuffer;
    use keydo_core_actions::Undo;
    use keydo_lsp::completion::AcceptCompletion;
    use keydo_lsp::completion::CancelCompletion;
    use keydo_lsp::completion::CompletionList;
    use keydo_lsp::completion::NextCompletion;
    use keydo_lsp::completion::PrevCompletion;
    use keydo_snippet::session::NextTabstop;
    use keydo_snippet::session::PrevTabstop;
    use keydo_snippet::session::SnippetSession;

    let layer =
        keymaps.push_layer(LayerId::new("keydo_simple_movement.defaults"), DEFAULT_LAYER_PRIORITY);

    layer.bind::<Editing>().action::<MoveLeft>().keys("Left");
    layer.bind::<Editing>().action::<MoveRight>().keys("Right");
    layer.bind::<Editing>().action::<MoveUp>().keys("Up");
    layer.bind::<Editing>().action::<MoveDown>().keys("Down");
    layer.bind::<Editing>().action::<MovePageUp>().keys("PageUp");
    layer.bind::<Editing>().action::<MovePageDown>().keys("PageDown");
    layer.bind::<Editing>().action::<MoveLineStart>().keys("Home");
    layer.bind::<Editing>().action::<MoveLineEnd>().keys("End");
    layer.bind::<Editing>().action::<MoveBufferStart>().keys("Ctrl+Home");
    layer.bind::<Editing>().action::<MoveBufferEnd>().keys("Ctrl+End");

    layer.bind::<Editing>().action::<SelectLeft>().keys("Shift+Left");
    layer.bind::<Editing>().action::<SelectRight>().keys("Shift+Right");
    layer.bind::<Editing>().action::<SelectUp>().keys("Shift+Up");
    layer.bind::<Editing>().action::<SelectDown>().keys("Shift+Down");
    layer.bind::<Editing>().action::<SelectPageUp>().keys("Shift+PageUp");
    layer.bind::<Editing>().action::<SelectPageDown>().keys("Shift+PageDown");
    layer.bind::<Editing>().action::<SelectLineStart>().keys("Shift+Home");
    layer.bind::<Editing>().action::<SelectLineEnd>().keys("Shift+End");
    layer.bind::<Editing>().action::<SelectBufferStart>().keys("Ctrl+Shift+Home");
    layer.bind::<Editing>().action::<SelectBufferEnd>().keys("Ctrl+Shift+End");
    layer.bind::<Editing>().action::<SelectAll>().keys("Ctrl+a");
    layer.bind::<Editing>().action::<ClearSelection>().keys("Esc");

    // Ctrl on Linux and Alt on macOS, whose terminals often send Alt with an arrow as Alt+b or
    // Alt+f.
    for keys in ["Ctrl+Left", "Alt+Left", "Alt+b"] {
        layer.bind::<Editing>().action::<MoveWordLeft>().keys(keys);
    }
    for keys in ["Ctrl+Right", "Alt+Right", "Alt+f"] {
        layer.bind::<Editing>().action::<MoveWordRight>().keys(keys);
    }
    for keys in ["Ctrl+Shift+Left", "Alt+Shift+Left"] {
        layer.bind::<Editing>().action::<SelectWordLeft>().keys(keys);
    }
    for keys in ["Ctrl+Shift+Right", "Alt+Shift+Right"] {
        layer.bind::<Editing>().action::<SelectWordRight>().keys(keys);
    }
    for keys in ["Ctrl+Backspace", "Alt+Backspace"] {
        layer.bind::<Editing>().action::<DeleteWordLeft>().keys(keys);
    }
    for keys in ["Ctrl+Delete", "Alt+Delete", "Alt+d"] {
        layer.bind::<Editing>().action::<DeleteWordRight>().keys(keys);
    }

    layer.bind::<Editing>().action::<Indent>().keys("Tab");
    layer.bind::<Editing>().action::<Outdent>().keys("Shift+Tab");
    layer.bind::<Editing>().action::<Copy>().keys("Ctrl+c");
    layer.bind::<Editing>().action::<Cut>().keys("Ctrl+x");
    layer.bind::<Editing>().action::<Paste>().keys("Ctrl+v");
    layer.bind::<Editing>().action::<Undo>().keys("Ctrl+z");
    // Ctrl+Z is Ctrl+Shift+z, which a terminal without the kitty protocol sends as Ctrl+z.
    for keys in ["Ctrl+y", "Ctrl+Z"] {
        layer.bind::<Editing>().action::<Redo>().keys(keys);
    }
    layer.bind::<Editing>().action::<SaveBuffer>().keys("Ctrl+s");

    // Over the editor's keys while a completion list or a snippet is up. With no mode to leave,
    // Esc has to close the list itself.
    for keys in ["Enter", "Tab"] {
        layer.bind::<CompletionList>().action::<AcceptCompletion>().keys(keys);
    }
    for keys in ["Down", "Ctrl+n"] {
        layer.bind::<CompletionList>().action::<NextCompletion>().keys(keys);
    }
    for keys in ["Up", "Ctrl+p"] {
        layer.bind::<CompletionList>().action::<PrevCompletion>().keys(keys);
    }
    layer.bind::<CompletionList>().action::<CancelCompletion>().keys("Esc");
    layer.bind::<SnippetSession>().action::<NextTabstop>().keys("Tab");
    layer.bind::<SnippetSession>().action::<PrevTabstop>().keys("Shift+Tab");
}
