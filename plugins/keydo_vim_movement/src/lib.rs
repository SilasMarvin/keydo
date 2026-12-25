//! Vim-style modal editing: operators with motions and text objects, counts, registers and visual
//! modes.
//!
//! Give the editor [`VimMovementFactory`] and add [`VimMovementPlugin`] with the plugins it
//! requires. The keys are in [`install_default_keymap`], and any of them can be bound again in a
//! layer above.
//!
//! Neovim is the reference: the tests replay what it does with the same keys. Where this differs
//! on purpose is listed in the README.

mod block;
mod carets;
mod change;
mod edit;
mod engine;
mod motion;
mod object;
mod operator;
mod register;
mod search;
mod state;
mod text;
mod visual;

pub mod actions;
#[cfg(test)]
mod tests;

use keydo_buffer_search::BufferSearchPlugin;
use keydo_command_palette::CommandPalettePlugin;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::input::TextInputMapper;
use keydo_core::keymap::BindingScope;
use keydo_core::keymap::KeySequence;
use keydo_core::keymap::KeymapLayer;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::register_mode;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::cursor::CursorStyle;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::movement::EditorMovement;
use keydo_core::tui::widget::editor::movement::EditorMovementFactory;
use keydo_core::tui::widget::editor::movement::EditorView;
use keydo_core::tui::widget::editor::movement::MovementOutcome;
use keydo_core::window::ModeChange;
use keydo_core::window::ModeChanged;
use keydo_core_actions::CloseWindow;
use keydo_core_actions::CoreActionsPlugin;
use keydo_core_actions::SaveAllBuffers;
use keydo_core_actions::SaveAndCloseWindow;
use keydo_core_actions::SaveBuffer;
use keydo_jump_list::JumpListPlugin;
use keydo_lsp::LspPlugin;
use ropey::RopeSlice;

use crate::actions::FinishInsert;
use crate::carets::Shape;
use crate::text::Text;

macro_rules! editor_mode {
    ($mode:ident, $id:literal, $title:literal, $desc:literal, counts: $counts:literal) => {
        #[doc = $desc]
        pub struct $mode;

        impl Mode for $mode {
            const ID: &'static str = concat!("keydo_vim_movement.editor.", $id);
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $desc;
            const COUNTS: bool = $counts;
            type Widget = Editor;
        }

        register_mode!($mode);
    };
}

editor_mode!(EditorNormal, "normal", "Normal", "Move and run commands.", counts: true);
editor_mode!(EditorInsert, "insert", "Insert", "Type text into the buffer.", counts: false);
editor_mode!(EditorVisual, "visual", "Visual", "Select characters.", counts: true);
editor_mode!(EditorVisualLine, "visual_line", "Visual Line", "Select lines.", counts: true);
editor_mode!(EditorVisualBlock, "visual_block", "Visual Block", "Select a block.", counts: true);
editor_mode!(
    EditorOperatorPending,
    "operator_pending",
    "Operator Pending",
    "Name what the operator applies to.",
    counts: true
);

pub struct VimMovementFactory;

impl EditorMovementFactory for VimMovementFactory {
    fn create(&self) -> Box<dyn EditorMovement> {
        Box::new(VimMovement::default())
    }

    fn default_mode(&self) -> ModeId {
        ModeId::of::<EditorNormal>()
    }
}

#[derive(Default)]
pub struct VimMovement {
    mapper: TextInputMapper,
}

impl EditorMovement for VimMovement {
    fn handle_input(
        &mut self,
        input: &TerminalInput,
        view: EditorView<'_>,
        mode: ModeId,
        _ctx: Ctx<'_, InWindow>,
    ) -> Option<MovementOutcome> {
        // Bound keys run their actions before input reaches here, so only typed text is left.
        if mode != ModeId::of::<EditorInsert>() {
            return None;
        }
        let intent = self.mapper.map(input)?;
        Some(MovementOutcome::Edit(view.edit(&intent)?))
    }

    fn cursor_style(&self, mode: &ModeId) -> CursorStyle {
        if *mode == ModeId::of::<EditorInsert>() {
            CursorStyle::Bar
        } else if *mode == ModeId::of::<EditorOperatorPending>() {
            CursorStyle::Underline
        } else {
            CursorStyle::Block
        }
    }

    /// In normal mode the cursor covers one character, never a line's end unless the line is
    /// empty. A longer selection, such as another plugin's jump to a match, leaves it at the start.
    fn normalize_selection(
        &self,
        selection: Selection,
        text: RopeSlice,
        mode: &ModeId,
    ) -> Selection {
        if *mode == ModeId::of::<EditorInsert>() {
            return selection;
        }
        if Shape::of(*mode) != Shape::Cursor {
            return selection.min_width_1(text);
        }
        let lines = Text::new(text);
        selection.transform(|range| {
            let mut cursor = Range::point(lines.on_char(range.from())).min_width_1(text);
            cursor.old_visual_position = range.old_visual_position;
            cursor
        })
    }
}

/// Vim-style modal editing.
pub struct VimMovementPlugin;

impl Plugin for VimMovementPlugin {
    type Requires =
        (CoreActionsPlugin, JumpListPlugin, LspPlugin, BufferSearchPlugin, CommandPalettePlugin);

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        let default_mode = registrar.config().editor_movement.default_mode();
        if default_mode != ModeId::of::<EditorNormal>() {
            tracing::warn!(
                %default_mode,
                "VimMovementPlugin is loaded but GlobalConfig::editor_movement is not \
                 VimMovementFactory; its keys will do nothing",
            );
        }
        install_default_keymap(registrar.default_keys());
        add_aliases(registrar);
        registrar.on::<ModeChanged>().call(Self::on_mode_changed);
        Ok(())
    }
}

impl VimMovementPlugin {
    /// Has the insert finished by an action, which runs after every plugin has heard of this.
    fn on_mode_changed(
        &mut self,
        change: &ModeChange,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        if change.from == ModeId::of::<EditorInsert>() {
            ctx.dispatch_action_here::<FinishInsert>(());
        }
        Ok(())
    }
}

/// What to type for a command in the palette, which `:` opens.
fn add_aliases(registrar: &mut PluginRegistrar<'_, VimMovementPlugin>) {
    registrar.alias::<SaveBuffer, _>("w");
    registrar.alias::<SaveBuffer, _>("w!");
    registrar.alias::<SaveAllBuffers, _>("wa");
    registrar.alias::<SaveAndCloseWindow, _>("wq");
    registrar.alias::<SaveAndCloseWindow, _>("wq!");
    registrar.alias::<SaveAndCloseWindow, _>("x");
    registrar.alias::<CloseWindow, _>("q");
    registrar.alias::<CloseWindow, _>("q!");
}

/// Binds the default keys in `layer`. [`VimMovementPlugin`] calls it.
pub fn install_default_keymap(layer: &mut KeymapLayer) {
    bind_motions::<EditorNormal>(layer);
    bind_motions::<EditorVisual>(layer);
    bind_motions::<EditorVisualLine>(layer);
    bind_motions::<EditorVisualBlock>(layer);
    bind_motions::<EditorOperatorPending>(layer);
    bind_operators::<EditorNormal>(layer);
    bind_operators::<EditorVisual>(layer);
    bind_operators::<EditorVisualLine>(layer);
    bind_operators::<EditorVisualBlock>(layer);
    bind_operators::<EditorOperatorPending>(layer);
    bind_view::<EditorNormal>(layer);
    bind_view::<EditorVisual>(layer);
    bind_view::<EditorVisualLine>(layer);
    bind_view::<EditorVisualBlock>(layer);
    bind_visual::<EditorVisual>(layer);
    bind_visual::<EditorVisualLine>(layer);
    bind_visual::<EditorVisualBlock>(layer);
    bind_visual_block(layer);
    bind_pending(layer);
    bind_normal(layer);
    bind_language_server(layer);
    bind_insert(layer);
    bind_popups(layer);
}

fn bind_motions<M: BindingScope + Mode<Widget = Editor>>(layer: &mut KeymapLayer) {
    use actions::*;

    for keys in ["h", "Left", "Backspace"] {
        layer.bind::<M>().action::<MoveCharLeft>().keys(keys);
    }
    for keys in ["l", "Right", "Space"] {
        layer.bind::<M>().action::<MoveCharRight>().keys(keys);
    }
    for keys in ["j", "Down", "Ctrl+n"] {
        layer.bind::<M>().action::<MoveDownLine>().keys(keys);
    }
    for keys in ["k", "Up", "Ctrl+p"] {
        layer.bind::<M>().action::<MoveUpLine>().keys(keys);
    }
    layer.bind::<M>().action::<MoveToNextWordStart>().keys("w");
    layer.bind::<M>().action::<MoveToPrevWordStart>().keys("b");
    layer.bind::<M>().action::<MoveToNextWordEnd>().keys("e");
    layer.bind::<M>().action::<MoveToNextLongWordStart>().keys("W");
    layer.bind::<M>().action::<MoveToPrevLongWordStart>().keys("B");
    layer.bind::<M>().action::<MoveToNextLongWordEnd>().keys("E");
    for keys in ["0", "Home"] {
        layer.bind::<M>().action::<GotoLineStart>().keys(keys);
    }
    for keys in ["$", "End"] {
        layer.bind::<M>().action::<GotoLineEnd>().keys(keys);
    }
    layer.bind::<M>().action::<GotoFirstNonBlank>().keys("^");
    layer.bind::<M>().action::<GotoColumn>().keys("|");
    // `+` joins modifiers when a key is written as text.
    layer.bind::<M>().action::<GotoNextLineFirstNonBlank>().keys(KeySequence::char('+'));
    layer.bind::<M>().action::<GotoNextLineFirstNonBlank>().keys("Enter");
    layer.bind::<M>().action::<GotoPrevLineFirstNonBlank>().keys("-");
    layer.bind::<M>().action::<GotoCurrentLineFirstNonBlank>().keys("_");
    layer.bind::<M>().action::<GotoLastLine>().keys("G");
    layer.bind::<M>().action::<GotoMatchingBracket>().keys("%");
    layer.bind::<M>().action::<MoveToNextParagraph>().keys("}");
    layer.bind::<M>().action::<MoveToPrevParagraph>().keys("{");
    layer.bind::<M>().action::<FindNextChar>().keys("f");
    layer.bind::<M>().action::<FindPrevChar>().keys("F");
    layer.bind::<M>().action::<FindTillNextChar>().keys("t");
    layer.bind::<M>().action::<FindTillPrevChar>().keys("T");
    layer.bind::<M>().action::<RepeatFind>().keys(";");
    layer.bind::<M>().action::<RepeatFindReversed>().keys(",");
    layer.bind::<M>().action::<Search>().keys("/");
    layer.bind::<M>().action::<SearchBackward>().keys("?");
    layer.bind::<M>().action::<GotoNextMatch>().keys("n");
    layer.bind::<M>().action::<GotoPrevMatch>().keys("N");
    layer.bind::<M>().action::<SearchWord>().keys("*");
    layer.bind::<M>().action::<SearchWordBackward>().keys("#");

    let mut goto = layer.group::<M>("g").title("Goto");
    goto.action::<GotoFirstLine>().keys("g");
    goto.action::<MoveToPrevWordEnd>().keys("e");
    goto.action::<MoveToPrevLongWordEnd>().keys("E");
    goto.action::<GotoLastNonBlank>().keys("_");
    goto.action::<MoveDownRow>().keys("j");
    goto.action::<MoveUpRow>().keys("k");
    goto.action::<SearchPartialWord>().keys("*");
    goto.action::<SearchPartialWordBackward>().keys("#");
}

fn bind_operators<M: BindingScope + Mode<Widget = Editor>>(layer: &mut KeymapLayer) {
    use actions::*;

    layer.bind::<M>().action::<Delete>().keys("d");
    layer.bind::<M>().action::<Change>().keys("c");
    layer.bind::<M>().action::<Yank>().keys("y");
    layer.bind::<M>().action::<Indent>().keys(">");
    layer.bind::<M>().action::<Unindent>().keys("<");
    layer.bind::<M>().action::<Reindent>().keys("=");

    let mut goto = layer.group::<M>("g").title("Goto");
    goto.action::<SwitchToLowercase>().keys("u");
    goto.action::<SwitchToUppercase>().keys("U");
    goto.action::<SwitchCase>().keys("~");
    goto.action::<ToggleComments>().keys("c");
}

/// Keys that finish an operator, besides motions.
fn bind_pending(layer: &mut KeymapLayer) {
    use actions::*;

    // `guu`, `gUU` and `g~~`.
    layer.bind::<EditorOperatorPending>().action::<SwitchToLowercase>().keys("u");
    layer.bind::<EditorOperatorPending>().action::<SwitchToUppercase>().keys("U");
    layer.bind::<EditorOperatorPending>().action::<SwitchCase>().keys("~");
    layer.bind::<EditorOperatorPending>().action::<SelectInsideTextObject>().keys("i");
    layer.bind::<EditorOperatorPending>().action::<SelectAroundTextObject>().keys("a");
    for keys in ["Esc", "Ctrl+c"] {
        layer.bind::<EditorOperatorPending>().action::<CancelCommand>().keys(keys);
    }
}

fn bind_view<M: BindingScope + Mode<Widget = Editor>>(layer: &mut KeymapLayer) {
    use actions::*;

    layer.bind::<M>().action::<MoveHalfPageDown>().keys("Ctrl+d");
    layer.bind::<M>().action::<MoveHalfPageUp>().keys("Ctrl+u");
    for keys in ["Ctrl+f", "PageDown"] {
        layer.bind::<M>().action::<MovePageDown>().keys(keys);
    }
    for keys in ["Ctrl+b", "PageUp"] {
        layer.bind::<M>().action::<MovePageUp>().keys(keys);
    }
    layer.bind::<M>().action::<ScrollDown>().keys("Ctrl+e");
    layer.bind::<M>().action::<ScrollUp>().keys("Ctrl+y");
    layer.bind::<M>().action::<GotoWindowTop>().keys("H");
    layer.bind::<M>().action::<GotoWindowCenter>().keys("M");
    layer.bind::<M>().action::<GotoWindowBottom>().keys("L");

    let mut view = layer.group::<M>("z").title("View");
    view.action::<AlignViewCenter>().keys("z");
    view.action::<AlignViewTop>().keys("t");
    view.action::<AlignViewBottom>().keys("b");
}

fn bind_visual<M: BindingScope + Mode<Widget = Editor>>(layer: &mut KeymapLayer) {
    use actions::*;
    use keydo_command_palette::OpenCommandPalette;

    for keys in ["Esc", "Ctrl+c"] {
        layer.bind::<M>().action::<ExitVisualMode>().keys(keys);
    }
    layer.bind::<M>().action::<EnterVisualMode>().keys("v");
    layer.bind::<M>().action::<EnterVisualLineMode>().keys("V");
    layer.bind::<M>().action::<EnterVisualBlockMode>().keys("Ctrl+v");
    layer.bind::<M>().action::<OpenCommandPalette>().keys(":");
    layer.bind::<M>().action::<SwapEnds>().keys("o");
    layer.bind::<M>().action::<SwapSides>().keys("O");
    layer.bind::<M>().action::<SelectInsideTextObject>().keys("i");
    layer.bind::<M>().action::<SelectAroundTextObject>().keys("a");
    layer.bind::<M>().action::<NameRegister>().keys("\"");
    for keys in ["x", "Delete"] {
        layer.bind::<M>().action::<Delete>().keys(keys);
    }
    layer.bind::<M>().action::<Change>().keys("s");
    layer.bind::<M>().action::<SwitchToLowercase>().keys("u");
    layer.bind::<M>().action::<SwitchToUppercase>().keys("U");
    layer.bind::<M>().action::<SwitchCase>().keys("~");
    layer.bind::<M>().action::<ReplaceSelection>().keys("r");
    layer.bind::<M>().action::<PasteOverSelection>().keys("p");
    layer.bind::<M>().action::<PasteOverSelectionWithoutYanking>().keys("P");
    layer.bind::<M>().action::<DeleteLines>().keys("D");
    layer.bind::<M>().action::<DeleteLinesOrBlock>().keys("X");
    layer.bind::<M>().action::<ChangeLines>().keys("C");
    for keys in ["S", "R"] {
        layer.bind::<M>().action::<SubstituteLines>().keys(keys);
    }
    layer.bind::<M>().action::<YankLines>().keys("Y");
    layer.bind::<M>().action::<JoinSelection>().keys("J");
    layer.bind::<M>().action::<JoinSelectionAsIs>().keys("g J");
}

/// Keys only a block has.
fn bind_visual_block(layer: &mut KeymapLayer) {
    use actions::*;

    layer.bind::<EditorVisualBlock>().action::<InsertBeforeBlock>().keys("I");
    layer.bind::<EditorVisualBlock>().action::<InsertAfterBlock>().keys("A");
}

fn bind_normal(layer: &mut KeymapLayer) {
    use actions::*;
    use keydo_command_palette::OpenCommandPalette;
    use keydo_jump_list::actions::JumpBackward;
    use keydo_jump_list::actions::JumpForward;

    layer.bind::<EditorNormal>().action::<CancelCommand>().keys("Esc");
    layer.bind::<EditorNormal>().action::<NameRegister>().keys("\"");

    layer.bind::<EditorNormal>().action::<InsertBefore>().keys("i");
    layer.bind::<EditorNormal>().action::<InsertAfter>().keys("a");
    layer.bind::<EditorNormal>().action::<InsertAtFirstNonBlank>().keys("I");
    layer.bind::<EditorNormal>().action::<InsertAtLineEnd>().keys("A");
    layer.bind::<EditorNormal>().action::<OpenLineBelow>().keys("o");
    layer.bind::<EditorNormal>().action::<OpenLineAbove>().keys("O");
    layer.bind::<EditorNormal>().action::<EnterVisualMode>().keys("v");
    layer.bind::<EditorNormal>().action::<EnterVisualLineMode>().keys("V");
    layer.bind::<EditorNormal>().action::<EnterVisualBlockMode>().keys("Ctrl+v");
    layer.bind::<EditorNormal>().action::<Reselect>().keys("g v");

    for keys in ["x", "Delete"] {
        layer.bind::<EditorNormal>().action::<DeleteChar>().keys(keys);
    }
    layer.bind::<EditorNormal>().action::<DeleteCharBack>().keys("X");
    layer.bind::<EditorNormal>().action::<DeleteToLineEnd>().keys("D");
    layer.bind::<EditorNormal>().action::<ChangeToLineEnd>().keys("C");
    layer.bind::<EditorNormal>().action::<SubstituteChar>().keys("s");
    layer.bind::<EditorNormal>().action::<SubstituteLine>().keys("S");
    layer.bind::<EditorNormal>().action::<YankToLineEnd>().keys("Y");
    layer.bind::<EditorNormal>().action::<PasteAfter>().keys("p");
    layer.bind::<EditorNormal>().action::<PasteBefore>().keys("P");
    layer.bind::<EditorNormal>().action::<ReplaceChar>().keys("r");
    layer.bind::<EditorNormal>().action::<SwitchCharCase>().keys("~");
    layer.bind::<EditorNormal>().action::<JoinLines>().keys("J");
    layer.bind::<EditorNormal>().action::<JoinLinesAsIs>().keys("g J");
    layer.bind::<EditorNormal>().action::<AddToNumber>().keys("Ctrl+a");
    layer.bind::<EditorNormal>().action::<SubtractFromNumber>().keys("Ctrl+x");
    layer.bind::<EditorNormal>().action::<RepeatLastChange>().keys(".");
    layer.bind::<EditorNormal>().action::<UndoChange>().keys("u");
    layer.bind::<EditorNormal>().action::<RedoChange>().keys("Ctrl+r");

    layer.bind::<EditorNormal>().action::<OpenCommandPalette>().keys(":");
    layer.bind::<EditorNormal>().action::<SaveAndCloseWindow>().keys("Z Z");

    // Tab is Ctrl+i to a terminal that cannot tell them apart.
    layer.bind::<EditorNormal>().action::<JumpBackward>().keys("Ctrl+o");
    for keys in ["Ctrl+i", "Tab"] {
        layer.bind::<EditorNormal>().action::<JumpForward>().keys(keys);
    }
}

/// Neovim's default language server keys, with `gd` and `gD`.
fn bind_language_server(layer: &mut KeymapLayer) {
    use keydo_core_actions::GotoFile;
    use keydo_lsp::GotoFirstDiagnostic;
    use keydo_lsp::GotoLastDiagnostic;
    use keydo_lsp::GotoNextDiagnostic;
    use keydo_lsp::GotoPrevDiagnostic;
    use keydo_lsp::code_action::OpenCodeActions;
    use keydo_lsp::goto::GotoDeclaration;
    use keydo_lsp::goto::GotoDefinition;
    use keydo_lsp::goto::GotoImplementation;
    use keydo_lsp::goto::GotoTypeDefinition;
    use keydo_lsp::hover::Hover;
    use keydo_lsp::references::FindReferences;
    use keydo_lsp::rename::RenameSymbol;
    use keydo_lsp::symbol::OpenDocumentSymbols;

    layer.bind::<EditorNormal>().action::<Hover>().keys("K");
    let mut goto = layer.group::<EditorNormal>("g").title("Goto");
    goto.action::<GotoDefinition>().keys("d");
    goto.action::<GotoDeclaration>().keys("D");
    goto.action::<GotoFile>().keys("f");
    goto.action::<OpenDocumentSymbols>().keys("O");
    goto.action::<RenameSymbol>().keys("r n");
    goto.action::<OpenCodeActions>().keys("r a");
    goto.action::<FindReferences>().keys("r r");
    goto.action::<GotoImplementation>().keys("r i");
    goto.action::<GotoTypeDefinition>().keys("r t");
    layer.bind::<EditorNormal>().action::<GotoNextDiagnostic>().keys("] d");
    layer.bind::<EditorNormal>().action::<GotoLastDiagnostic>().keys("] D");
    layer.bind::<EditorNormal>().action::<GotoPrevDiagnostic>().keys("[ d");
    layer.bind::<EditorNormal>().action::<GotoFirstDiagnostic>().keys("[ D");
}

fn bind_insert(layer: &mut KeymapLayer) {
    use actions::*;
    use keydo_core_actions::indent::InsertTab;

    for keys in ["Esc", "Ctrl+c"] {
        layer.bind::<EditorInsert>().action::<ExitInsertMode>().keys(keys);
    }
    layer.bind::<EditorInsert>().action::<MoveLeftInInsertMode>().keys("Left");
    layer.bind::<EditorInsert>().action::<MoveRightInInsertMode>().keys("Right");
    layer.bind::<EditorInsert>().action::<MoveUpInInsertMode>().keys("Up");
    layer.bind::<EditorInsert>().action::<MoveDownInInsertMode>().keys("Down");
    layer.bind::<EditorInsert>().action::<GotoLineStartInInsertMode>().keys("Home");
    layer.bind::<EditorInsert>().action::<GotoLineEndInInsertMode>().keys("End");
    layer.bind::<EditorInsert>().action::<DeleteWordBack>().keys("Ctrl+w");
    layer.bind::<EditorInsert>().action::<DeleteLineBack>().keys("Ctrl+u");
    layer.bind::<EditorInsert>().action::<InsertRegister>().keys("Ctrl+r");
    layer.bind::<EditorInsert>().action::<InsertTab>().keys("Tab");
}

fn bind_popups(layer: &mut KeymapLayer) {
    use keydo_lsp::completion::AcceptCompletion;
    use keydo_lsp::completion::CancelCompletion;
    use keydo_lsp::completion::CompletionList;
    use keydo_lsp::completion::NextCompletion;
    use keydo_lsp::completion::PrevCompletion;
    use keydo_lsp::hover::HoverPopup;
    use keydo_lsp::hover::ScrollHoverDown;
    use keydo_lsp::hover::ScrollHoverUp;
    use keydo_snippet::session::GotoNextTabstop;
    use keydo_snippet::session::GotoPrevTabstop;
    use keydo_snippet::session::SnippetSession;

    // Over insert mode while the list is up. Esc is left to the editor: leaving insert closes it.
    for keys in ["Enter", "Ctrl+y"] {
        layer.bind::<CompletionList>().action::<AcceptCompletion>().keys(keys);
    }
    for keys in ["Tab", "Down", "Ctrl+n"] {
        layer.bind::<CompletionList>().action::<NextCompletion>().keys(keys);
    }
    for keys in ["Shift+Tab", "Up", "Ctrl+p"] {
        layer.bind::<CompletionList>().action::<PrevCompletion>().keys(keys);
    }
    layer.bind::<CompletionList>().action::<CancelCompletion>().keys("Ctrl+e");

    layer.bind::<HoverPopup>().action::<ScrollHoverDown>().keys("Ctrl+d");
    layer.bind::<HoverPopup>().action::<ScrollHoverUp>().keys("Ctrl+u");

    layer.bind::<SnippetSession>().action::<GotoNextTabstop>().keys("Tab");
    layer.bind::<SnippetSession>().action::<GotoPrevTabstop>().keys("Shift+Tab");
}
