//! Helix-style modal movement for the keydo editor.
//!
//! This plugin provides:
//! - `EditorNormal`, `EditorSelect`, and `EditorInsert` modes for the editor widget.
//! - Widget actions wrapping the editor's built-in movements.
//! - A default keymap layer with helix-style bindings (overridable by higher-priority user layers).
//! - [`HelixMovementFactory`], the `EditorMovement` provider that handles insert-mode text input
//!   and per-mode cursor styles.
//!
//! Install it by setting `GlobalConfig::editor_movement` to
//! `Arc::new(HelixMovementFactory)` and adding [`HelixMovementPlugin`] to the
//! builder.

use keydo_core::context::Ctx;
use keydo_core::context::InWindow;
use keydo_core::input::TextInputMapper;
use keydo_core::keymap::KeymapLayer;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::register_mode;
use keydo_core::selection::Selection;
use keydo_core::term::TerminalInput;
use keydo_core::tui::widget::cursor::CursorStyle;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::movement::EditorMovement;
use keydo_core::tui::widget::editor::movement::EditorMovementFactory;
use keydo_core::tui::widget::editor::movement::EditorView;
use keydo_core::tui::widget::editor::movement::MovementOutcome;
use keydo_jump_list::JumpListPlugin;
use keydo_lsp::LspPlugin;
use ropey::RopeSlice;

pub mod actions;

pub struct EditorNormal;

impl Mode for EditorNormal {
    const ID: &'static str = "keydo_helix_movement.editor.normal";
    const TITLE: &'static str = "Normal";
    const DESCRIPTION: &'static str = "Navigate and manipulate selections.";
    const COUNTS: bool = true;
    type Widget = Editor;
}

register_mode!(EditorNormal);

pub struct EditorInsert;

impl Mode for EditorInsert {
    const ID: &'static str = "keydo_helix_movement.editor.insert";
    const TITLE: &'static str = "Insert";
    const DESCRIPTION: &'static str = "Insert text at the cursor.";
    type Widget = Editor;
}

register_mode!(EditorInsert);

pub struct EditorSelect;

impl Mode for EditorSelect {
    const ID: &'static str = "keydo_helix_movement.editor.select";
    const TITLE: &'static str = "Select";
    const DESCRIPTION: &'static str = "Extend selections while moving.";
    const COUNTS: bool = true;
    type Widget = Editor;
}

register_mode!(EditorSelect);

pub struct HelixMovementFactory;

impl EditorMovementFactory for HelixMovementFactory {
    fn create(&self) -> Box<dyn EditorMovement> {
        Box::new(HelixMovement::default())
    }

    fn default_mode(&self) -> ModeId {
        ModeId::of::<EditorNormal>()
    }
}

#[derive(Default)]
pub struct HelixMovement {
    mapper: TextInputMapper,
}

impl EditorMovement for HelixMovement {
    fn handle_input(
        &mut self,
        input: &TerminalInput,
        view: EditorView<'_>,
        mode: ModeId,
        _ctx: Ctx<'_, InWindow>,
    ) -> Option<MovementOutcome> {
        // Commands are dispatched through mode-scoped keymap bindings before
        // input reaches this handler; only insert-mode text input is left.
        if mode != ModeId::of::<EditorInsert>() {
            return None;
        }

        let intent = self.mapper.map(input)?;
        let edit = view.edit(&intent)?;
        Some(MovementOutcome::Edit(edit))
    }

    fn cursor_style(&self, mode: &ModeId) -> CursorStyle {
        if *mode == ModeId::of::<EditorInsert>() { CursorStyle::Bar } else { CursorStyle::Block }
    }

    /// In helix the block cursor *is* the selection: a bare cursor selects the
    /// grapheme it sits on, so every operation downstream can read the range it is
    /// handed instead of deciding what an empty one means.
    ///
    /// An insert-mode caret is a genuine zero-width position, and is left alone.
    fn normalize_selection(
        &self,
        selection: Selection,
        text: RopeSlice,
        mode: &ModeId,
    ) -> Selection {
        if *mode == ModeId::of::<EditorNormal>() || *mode == ModeId::of::<EditorSelect>() {
            selection.min_width_1(text)
        } else {
            selection
        }
    }
}

/// Helix-style modal movement.
pub struct HelixMovementPlugin;

impl Plugin for HelixMovementPlugin {
    type Requires = (JumpListPlugin, LspPlugin);

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        // The movement factory lives in GlobalConfig, which is frozen before
        // plugins load; warn if the user forgot to install it.
        let default_mode = registrar.config().editor_movement.default_mode();
        if default_mode != ModeId::of::<EditorNormal>() {
            tracing::warn!(
                %default_mode,
                "HelixMovementPlugin is loaded but GlobalConfig::editor_movement is not \
                 HelixMovementFactory; insert mode will not work as expected",
            );
        }

        install_default_keymap(registrar.default_keys());
        Ok(())
    }
}

/// Binds the default keys in `layer`. [`HelixMovementPlugin`] calls it.
pub fn install_default_keymap(layer: &mut KeymapLayer) {
    use actions::*;
    use keydo_clipboard::PasteAfter;
    use keydo_clipboard::PasteBefore;
    use keydo_clipboard::PasteSystemClipboardAfter;
    use keydo_clipboard::PasteSystemClipboardBefore;
    use keydo_clipboard::ReplaceWithSystemClipboard;
    use keydo_clipboard::ReplaceWithYanked;
    use keydo_clipboard::Yank;
    use keydo_clipboard::YankToSystemClipboard;
    use keydo_core_actions::ToggleBlockComments;
    use keydo_core_actions::ToggleComments;
    use keydo_core_actions::ToggleLineComments;
    use keydo_core_actions::indent::InsertTab;
    use keydo_core_actions::indent::ReindentSelection;
    use keydo_core_actions::indent::SmartTab;
    use keydo_flash::actions::ExtendToWord;
    use keydo_flash::actions::JumpToWord;
    use keydo_jump_list::actions::JumpBackward;
    use keydo_jump_list::actions::JumpForward;
    use keydo_jump_list::actions::SaveSelection;
    use keydo_jump_list::picker::OpenJumpList;
    use keydo_lsp::FirstDiagnostic;
    use keydo_lsp::LastDiagnostic;
    use keydo_lsp::NextDiagnostic;
    use keydo_lsp::PrevDiagnostic;
    use keydo_lsp::code_action::CodeActions;
    use keydo_lsp::completion::AcceptCompletion;
    use keydo_lsp::completion::CancelCompletion;
    use keydo_lsp::completion::CompletionList;
    use keydo_lsp::completion::NextCompletion;
    use keydo_lsp::completion::PrevCompletion;
    use keydo_lsp::goto::GotoDefinition;
    use keydo_lsp::hover::Hover;
    use keydo_lsp::hover::HoverPopup;
    use keydo_lsp::hover::ScrollHoverDown;
    use keydo_lsp::hover::ScrollHoverUp;
    use keydo_lsp::references::FindReferences;
    use keydo_lsp::rename::Rename;
    use keydo_lsp::symbol::DocumentSymbols;
    use keydo_lsp::symbol::WorkspaceSymbols;
    use keydo_snippet::session::NextTabstop;
    use keydo_snippet::session::PrevTabstop;
    use keydo_snippet::session::SnippetSession;

    // Movement: chars and lines.
    layer.bind::<EditorNormal>().action::<MoveCharLeft>().keys("h");
    layer.bind::<EditorNormal>().action::<MoveCharLeft>().keys("Left");
    layer.bind::<EditorNormal>().action::<MoveCharRight>().keys("l");
    layer.bind::<EditorNormal>().action::<MoveCharRight>().keys("Right");
    layer.bind::<EditorNormal>().action::<MoveVisualLineUp>().keys("k");
    layer.bind::<EditorNormal>().action::<MoveVisualLineUp>().keys("Up");
    layer.bind::<EditorNormal>().action::<MoveVisualLineDown>().keys("j");
    layer.bind::<EditorNormal>().action::<MoveVisualLineDown>().keys("Down");

    // Movement: words.
    layer.bind::<EditorNormal>().action::<MoveNextWordStart>().keys("w");
    layer.bind::<EditorNormal>().action::<MovePrevWordStart>().keys("b");
    layer.bind::<EditorNormal>().action::<MoveNextWordEnd>().keys("e");
    layer.bind::<EditorNormal>().action::<MoveNextLongWordStart>().keys("W");
    layer.bind::<EditorNormal>().action::<MovePrevLongWordStart>().keys("B");
    layer.bind::<EditorNormal>().action::<MoveNextLongWordEnd>().keys("E");

    // Movement: paragraphs.
    layer.bind::<EditorNormal>().action::<MoveNextParagraph>().keys("] p");
    layer.bind::<EditorNormal>().action::<MovePrevParagraph>().keys("[ p");

    // Unimpaired: add a blank line without entering insert mode.
    layer.bind::<EditorNormal>().action::<InsertNewlineBelow>().keys("] Space");
    layer.bind::<EditorNormal>().action::<InsertNewlineAbove>().keys("[ Space");

    // Goto: lines and the document.
    layer.bind::<EditorNormal>().action::<GotoLineStart>().keys("g h");
    layer.bind::<EditorNormal>().action::<GotoLineStart>().keys("Home");
    layer.bind::<EditorNormal>().action::<GotoLineEnd>().keys("g l");
    layer.bind::<EditorNormal>().action::<GotoLineEnd>().keys("End");
    layer.bind::<EditorNormal>().action::<GotoFirstNonWhitespace>().keys("g s");
    layer.bind::<EditorNormal>().action::<GotoFileStart>().keys("g g");
    layer.bind::<EditorNormal>().action::<GotoLastLine>().keys("g e");
    layer.bind::<EditorNormal>().action::<GotoLine>().keys("G");
    layer.bind::<EditorNormal>().action::<GotoColumn>().keys("g |");

    // Jump list. Tab is Ctrl+i to a terminal that cannot tell them apart.
    layer.bind::<EditorNormal>().action::<JumpBackward>().keys("Ctrl+o");
    layer.bind::<EditorNormal>().action::<JumpForward>().keys("Ctrl+i");
    layer.bind::<EditorNormal>().action::<JumpForward>().keys("Tab");
    layer.bind::<EditorNormal>().action::<SaveSelection>().keys("Ctrl+s");
    layer.bind::<EditorNormal>().action::<OpenJumpList>().keys("Leader j");

    // Goto: textual (non-visual) line movement.
    layer.bind::<EditorNormal>().action::<MoveLineDown>().keys("g j");
    layer.bind::<EditorNormal>().action::<MoveLineUp>().keys("g k");

    // Goto: the viewport.
    layer.bind::<EditorNormal>().action::<GotoWindowTop>().keys("g t");
    layer.bind::<EditorNormal>().action::<GotoWindowCenter>().keys("g c");
    layer.bind::<EditorNormal>().action::<GotoWindowBottom>().keys("g b");
    layer.bind::<EditorNormal>().action::<JumpToWord>().keys("g w");

    // Match: the bracket under the cursor, text objects and surrounding pairs.
    layer.bind::<EditorNormal>().action::<GotoMatchingBracket>().keys("m m");
    layer.bind::<EditorNormal>().action::<SelectTextObjectInside>().keys("m i");
    layer.bind::<EditorNormal>().action::<SelectTextObjectAround>().keys("m a");
    layer.bind::<EditorNormal>().action::<SurroundAdd>().keys("m s");
    layer.bind::<EditorNormal>().action::<SurroundReplace>().keys("m r");
    layer.bind::<EditorNormal>().action::<SurroundDelete>().keys("m d");

    // Find/till char: each claims the keystream, so the next key is the target.
    layer.bind::<EditorNormal>().action::<FindNextChar>().keys("f");
    layer.bind::<EditorNormal>().action::<FindPrevChar>().keys("F");
    layer.bind::<EditorNormal>().action::<FindTillChar>().keys("t");
    layer.bind::<EditorNormal>().action::<TillPrevChar>().keys("T");

    // Replace char
    layer.bind::<EditorNormal>().action::<ReplaceChar>().keys("r");

    // Movement: pages.
    layer.bind::<EditorNormal>().action::<MoveHalfPageUp>().keys("Ctrl+u");
    layer.bind::<EditorNormal>().action::<MoveHalfPageDown>().keys("Ctrl+d");
    layer.bind::<EditorNormal>().action::<MovePageUp>().keys("Ctrl+b");
    layer.bind::<EditorNormal>().action::<MovePageUp>().keys("PageUp");
    layer.bind::<EditorNormal>().action::<MovePageDown>().keys("Ctrl+f");
    layer.bind::<EditorNormal>().action::<MovePageDown>().keys("PageDown");

    // View: alignment and scrolling.
    layer.bind::<EditorNormal>().action::<AlignViewCenter>().keys("z z");
    layer.bind::<EditorNormal>().action::<AlignViewCenter>().keys("z c");
    layer.bind::<EditorNormal>().action::<AlignViewTop>().keys("z t");
    layer.bind::<EditorNormal>().action::<AlignViewBottom>().keys("z b");
    layer.bind::<EditorNormal>().action::<AlignViewMiddle>().keys("z m");
    layer.bind::<EditorNormal>().action::<ScrollDown>().keys("z j");
    layer.bind::<EditorNormal>().action::<ScrollDown>().keys("z Down");
    layer.bind::<EditorNormal>().action::<ScrollUp>().keys("z k");
    layer.bind::<EditorNormal>().action::<ScrollUp>().keys("z Up");
    layer.bind::<EditorNormal>().action::<MovePageUp>().keys("z Ctrl+b");
    layer.bind::<EditorNormal>().action::<MovePageUp>().keys("z PageUp");
    layer.bind::<EditorNormal>().action::<MovePageDown>().keys("z Ctrl+f");
    layer.bind::<EditorNormal>().action::<MovePageDown>().keys("z PageDown");
    layer.bind::<EditorNormal>().action::<MoveHalfPageUp>().keys("z Ctrl+u");
    layer.bind::<EditorNormal>().action::<MoveHalfPageDown>().keys("z Ctrl+d");

    // Selection manipulation.
    layer.bind::<EditorNormal>().action::<ExtendLineBelow>().keys("x");
    layer.bind::<EditorNormal>().action::<ExtendToLineBounds>().keys("X");
    layer.bind::<EditorNormal>().action::<ShrinkToLineBounds>().keys("Alt+x");
    layer.bind::<EditorNormal>().action::<CollapseSelection>().keys(";");
    layer.bind::<EditorNormal>().action::<FlipSelections>().keys("Alt+;");
    layer.bind::<EditorNormal>().action::<EnsureSelectionsForward>().keys("Alt+:");
    layer.bind::<EditorNormal>().action::<SelectAll>().keys("%");
    layer.bind::<EditorNormal>().action::<TrimSelections>().keys("_");
    layer.bind::<EditorNormal>().action::<KeepPrimarySelection>().keys(",");
    layer.bind::<EditorNormal>().action::<CopySelectionOnNextLine>().keys("C");
    layer.bind::<EditorNormal>().action::<CopySelectionOnPrevLine>().keys("Alt+C");
    layer.bind::<EditorNormal>().action::<RemovePrimarySelection>().keys("Alt+,");
    layer.bind::<EditorNormal>().action::<RotateSelectionsBackward>().keys("(");
    layer.bind::<EditorNormal>().action::<RotateSelectionsForward>().keys(")");
    layer.bind::<EditorNormal>().action::<MergeSelections>().keys("Alt+-");
    layer.bind::<EditorNormal>().action::<MergeConsecutiveSelections>().keys("Alt+_");
    layer.bind::<EditorNormal>().action::<SplitSelectionOnNewline>().keys("Alt+s");

    // Syntax-tree selection.
    layer.bind::<EditorNormal>().action::<ExpandSelection>().keys("Alt+o");
    layer.bind::<EditorNormal>().action::<ExpandSelection>().keys("Alt+Up");
    layer.bind::<EditorNormal>().action::<ShrinkSelection>().keys("Alt+i");
    layer.bind::<EditorNormal>().action::<ShrinkSelection>().keys("Alt+Down");
    layer.bind::<EditorNormal>().action::<SelectNextSibling>().keys("Alt+n");
    layer.bind::<EditorNormal>().action::<MoveParentNodeEnd>().keys("Alt+e");
    layer.bind::<EditorNormal>().action::<MoveParentNodeStart>().keys("Alt+b");
    layer.bind::<EditorNormal>().action::<SelectNextSibling>().keys("Alt+Right");
    layer.bind::<EditorNormal>().action::<SelectPrevSibling>().keys("Alt+p");
    layer.bind::<EditorNormal>().action::<SelectPrevSibling>().keys("Alt+Left");

    // Edits.
    layer.bind::<EditorNormal>().action::<DeleteSelection>().keys("d");
    layer.bind::<EditorNormal>().action::<DeleteSelectionNoYank>().keys("Alt+d");
    layer.bind::<EditorNormal>().action::<keydo_core_actions::Undo>().keys("u");
    layer.bind::<EditorNormal>().action::<keydo_core_actions::Redo>().keys("U");

    // Case switching: toggle / lowercase / uppercase. Same action in normal
    // and select mode; the keymap layer binds both.
    layer.bind::<EditorNormal>().action::<SwitchCase>().keys("~");
    layer.bind::<EditorNormal>().action::<SwitchToLowercase>().keys("`");
    layer.bind::<EditorNormal>().action::<SwitchToUppercase>().keys("Alt+`");

    // Increment / decrement the integer in every selected range.
    layer.bind::<EditorNormal>().action::<IncrementNumber>().keys("Ctrl+a");
    layer.bind::<EditorNormal>().action::<DecrementNumber>().keys("Ctrl+x");

    // Indent / unindent.
    layer.bind::<EditorNormal>().action::<IndentSelection>().keys(">");
    layer.bind::<EditorNormal>().action::<UnindentSelection>().keys("<");
    layer.bind::<EditorNormal>().action::<ReindentSelection>().keys("=");
    layer.bind::<EditorNormal>().action::<JoinSelections>().keys("J");
    layer.bind::<EditorNormal>().action::<JoinSelectionsSpace>().keys("Alt+J");
    layer.bind::<EditorNormal>().action::<ToggleComments>().keys("Ctrl+c");
    layer.bind::<EditorNormal>().action::<ToggleComments>().keys("Leader c");
    layer.bind::<EditorNormal>().action::<ToggleBlockComments>().keys("Leader C");
    layer.bind::<EditorNormal>().action::<ToggleLineComments>().keys("Leader Alt+c");

    // Yank and paste: the bare keys use keydo's own register, the leader keys the system
    // clipboard.
    layer.bind::<EditorNormal>().action::<Yank>().keys("y");
    layer.bind::<EditorNormal>().action::<PasteAfter>().keys("p");
    layer.bind::<EditorNormal>().action::<PasteBefore>().keys("P");
    layer.bind::<EditorNormal>().action::<ReplaceWithYanked>().keys("R");
    layer.bind::<EditorNormal>().action::<YankToSystemClipboard>().keys("Leader y");
    layer.bind::<EditorNormal>().action::<PasteSystemClipboardAfter>().keys("Leader p");
    layer.bind::<EditorNormal>().action::<PasteSystemClipboardBefore>().keys("Leader P");
    layer.bind::<EditorNormal>().action::<ReplaceWithSystemClipboard>().keys("Leader R");

    // Language server.
    layer.bind::<EditorNormal>().action::<GotoDefinition>().keys("g d");
    layer.bind::<EditorNormal>().action::<FindReferences>().keys("g r");
    layer.bind::<EditorNormal>().action::<Hover>().keys("Leader k");
    layer.bind::<EditorNormal>().action::<NextDiagnostic>().keys("] d");
    layer.bind::<EditorNormal>().action::<PrevDiagnostic>().keys("[ d");
    layer.bind::<EditorNormal>().action::<LastDiagnostic>().keys("] D");
    layer.bind::<EditorNormal>().action::<FirstDiagnostic>().keys("[ D");
    layer.bind::<EditorNormal>().action::<Rename>().keys("Leader r");
    layer.bind::<EditorNormal>().action::<CodeActions>().keys("Leader a");
    layer.bind::<EditorNormal>().action::<DocumentSymbols>().keys("Leader s");
    layer.bind::<EditorNormal>().action::<WorkspaceSymbols>().keys("Leader S");

    // Mode changes.
    layer.bind::<EditorNormal>().action::<InsertBefore>().keys("i");
    layer.bind::<EditorNormal>().action::<ChangeSelection>().keys("c");
    layer.bind::<EditorNormal>().action::<ChangeSelectionNoYank>().keys("Alt+c");
    layer.bind::<EditorNormal>().action::<AppendAfter>().keys("a");
    layer.bind::<EditorNormal>().action::<InsertAtLineStart>().keys("I");
    layer.bind::<EditorNormal>().action::<AppendAtLineEnd>().keys("A");
    layer.bind::<EditorNormal>().action::<OpenBelow>().keys("o");
    layer.bind::<EditorNormal>().action::<OpenAbove>().keys("O");
    layer.bind::<EditorNormal>().action::<EnterSelectMode>().keys("v");
    layer.bind::<EditorInsert>().action::<ExitInsertMode>().keys("Esc");

    // Select mode: the same motions, but they extend the selection.
    layer.bind::<EditorSelect>().action::<ExitSelectMode>().keys("v");
    layer.bind::<EditorSelect>().action::<ExitSelectMode>().keys("Esc");

    layer.bind::<EditorSelect>().action::<ExtendCharLeft>().keys("h");
    layer.bind::<EditorSelect>().action::<ExtendCharLeft>().keys("Left");
    layer.bind::<EditorSelect>().action::<ExtendCharRight>().keys("l");
    layer.bind::<EditorSelect>().action::<ExtendCharRight>().keys("Right");
    layer.bind::<EditorSelect>().action::<ExtendVisualLineUp>().keys("k");
    layer.bind::<EditorSelect>().action::<ExtendVisualLineUp>().keys("Up");
    layer.bind::<EditorSelect>().action::<ExtendVisualLineDown>().keys("j");
    layer.bind::<EditorSelect>().action::<ExtendVisualLineDown>().keys("Down");

    layer.bind::<EditorSelect>().action::<ExtendNextWordStart>().keys("w");
    layer.bind::<EditorSelect>().action::<ExtendPrevWordStart>().keys("b");
    layer.bind::<EditorSelect>().action::<ExtendNextWordEnd>().keys("e");
    layer.bind::<EditorSelect>().action::<ExtendNextLongWordStart>().keys("W");
    layer.bind::<EditorSelect>().action::<ExtendPrevLongWordStart>().keys("B");
    layer.bind::<EditorSelect>().action::<ExtendNextLongWordEnd>().keys("E");

    layer.bind::<EditorSelect>().action::<ExtendNextParagraph>().keys("] p");
    layer.bind::<EditorSelect>().action::<ExtendPrevParagraph>().keys("[ p");

    layer.bind::<EditorSelect>().action::<NextDiagnostic>().keys("] d");
    layer.bind::<EditorSelect>().action::<PrevDiagnostic>().keys("[ d");
    layer.bind::<EditorSelect>().action::<LastDiagnostic>().keys("] D");
    layer.bind::<EditorSelect>().action::<FirstDiagnostic>().keys("[ D");

    // Unimpaired: add a blank line without entering insert mode.
    layer.bind::<EditorSelect>().action::<InsertNewlineBelow>().keys("] Space");
    layer.bind::<EditorSelect>().action::<InsertNewlineAbove>().keys("[ Space");

    // Find/till char: same keystream claim, but extend the selection.
    layer.bind::<EditorSelect>().action::<ExtendFindNextChar>().keys("f");
    layer.bind::<EditorSelect>().action::<ExtendFindPrevChar>().keys("F");
    layer.bind::<EditorSelect>().action::<ExtendFindTillChar>().keys("t");
    layer.bind::<EditorSelect>().action::<ExtendTillPrevChar>().keys("T");

    // Replace char
    layer.bind::<EditorSelect>().action::<ReplaceChar>().keys("r");

    layer.bind::<EditorSelect>().action::<ExtendLineStart>().keys("g h");
    layer.bind::<EditorSelect>().action::<ExtendLineStart>().keys("Home");
    layer.bind::<EditorSelect>().action::<ExtendLineEnd>().keys("g l");
    layer.bind::<EditorSelect>().action::<ExtendLineEnd>().keys("End");
    layer.bind::<EditorSelect>().action::<ExtendFirstNonWhitespace>().keys("g s");
    layer.bind::<EditorSelect>().action::<ExtendFileStart>().keys("g g");
    layer.bind::<EditorSelect>().action::<ExtendLastLine>().keys("g e");
    layer.bind::<EditorSelect>().action::<ExtendLine>().keys("G");
    layer.bind::<EditorSelect>().action::<ExtendColumn>().keys("g |");
    layer.bind::<EditorSelect>().action::<JumpBackward>().keys("Ctrl+o");
    layer.bind::<EditorSelect>().action::<JumpForward>().keys("Ctrl+i");
    layer.bind::<EditorSelect>().action::<JumpForward>().keys("Tab");
    layer.bind::<EditorSelect>().action::<SaveSelection>().keys("Ctrl+s");
    layer.bind::<EditorSelect>().action::<ExtendLineDown>().keys("g j");
    layer.bind::<EditorSelect>().action::<ExtendLineUp>().keys("g k");
    layer.bind::<EditorSelect>().action::<ExtendWindowTop>().keys("g t");
    layer.bind::<EditorSelect>().action::<ExtendWindowCenter>().keys("g c");
    layer.bind::<EditorSelect>().action::<ExtendWindowBottom>().keys("g b");
    layer.bind::<EditorSelect>().action::<ExtendToWord>().keys("g w");
    layer.bind::<EditorSelect>().action::<ExtendMatchingBracket>().keys("m m");
    layer.bind::<EditorSelect>().action::<SelectTextObjectInside>().keys("m i");
    layer.bind::<EditorSelect>().action::<SelectTextObjectAround>().keys("m a");
    layer.bind::<EditorSelect>().action::<SurroundAdd>().keys("m s");
    layer.bind::<EditorSelect>().action::<SurroundReplace>().keys("m r");
    layer.bind::<EditorSelect>().action::<SurroundDelete>().keys("m d");

    layer.bind::<EditorSelect>().action::<ExtendHalfPageUp>().keys("Ctrl+u");
    layer.bind::<EditorSelect>().action::<ExtendHalfPageDown>().keys("Ctrl+d");
    layer.bind::<EditorSelect>().action::<ExtendPageUp>().keys("Ctrl+b");
    layer.bind::<EditorSelect>().action::<ExtendPageUp>().keys("PageUp");
    layer.bind::<EditorSelect>().action::<ExtendPageDown>().keys("Ctrl+f");
    layer.bind::<EditorSelect>().action::<ExtendPageDown>().keys("PageDown");

    layer.bind::<EditorSelect>().action::<AlignViewCenter>().keys("z z");
    layer.bind::<EditorSelect>().action::<AlignViewCenter>().keys("z c");
    layer.bind::<EditorSelect>().action::<AlignViewTop>().keys("z t");
    layer.bind::<EditorSelect>().action::<AlignViewBottom>().keys("z b");
    layer.bind::<EditorSelect>().action::<AlignViewMiddle>().keys("z m");
    layer.bind::<EditorSelect>().action::<ExtendScrollDown>().keys("z j");
    layer.bind::<EditorSelect>().action::<ExtendScrollDown>().keys("z Down");
    layer.bind::<EditorSelect>().action::<ExtendScrollUp>().keys("z k");
    layer.bind::<EditorSelect>().action::<ExtendScrollUp>().keys("z Up");
    layer.bind::<EditorSelect>().action::<ExtendPageUp>().keys("z Ctrl+b");
    layer.bind::<EditorSelect>().action::<ExtendPageUp>().keys("z PageUp");
    layer.bind::<EditorSelect>().action::<ExtendPageDown>().keys("z Ctrl+f");
    layer.bind::<EditorSelect>().action::<ExtendPageDown>().keys("z PageDown");
    layer.bind::<EditorSelect>().action::<ExtendHalfPageUp>().keys("z Ctrl+u");
    layer.bind::<EditorSelect>().action::<ExtendHalfPageDown>().keys("z Ctrl+d");

    layer.bind::<EditorSelect>().action::<ExtendLineBelow>().keys("x");
    layer.bind::<EditorSelect>().action::<ExtendToLineBounds>().keys("X");
    layer.bind::<EditorSelect>().action::<ShrinkToLineBounds>().keys("Alt+x");
    layer.bind::<EditorSelect>().action::<CollapseSelection>().keys(";");
    layer.bind::<EditorSelect>().action::<FlipSelections>().keys("Alt+;");
    layer.bind::<EditorSelect>().action::<EnsureSelectionsForward>().keys("Alt+:");
    layer.bind::<EditorSelect>().action::<SelectAll>().keys("%");
    layer.bind::<EditorSelect>().action::<TrimSelections>().keys("_");
    layer.bind::<EditorSelect>().action::<KeepPrimarySelection>().keys(",");
    layer.bind::<EditorSelect>().action::<CopySelectionOnNextLine>().keys("C");
    layer.bind::<EditorSelect>().action::<CopySelectionOnPrevLine>().keys("Alt+C");
    layer.bind::<EditorSelect>().action::<RemovePrimarySelection>().keys("Alt+,");
    layer.bind::<EditorSelect>().action::<RotateSelectionsBackward>().keys("(");
    layer.bind::<EditorSelect>().action::<RotateSelectionsForward>().keys(")");
    layer.bind::<EditorSelect>().action::<MergeSelections>().keys("Alt+-");
    layer.bind::<EditorSelect>().action::<MergeConsecutiveSelections>().keys("Alt+_");
    layer.bind::<EditorSelect>().action::<SplitSelectionOnNewline>().keys("Alt+s");

    layer.bind::<EditorSelect>().action::<ExpandSelection>().keys("Alt+o");
    layer.bind::<EditorSelect>().action::<ExpandSelection>().keys("Alt+Up");
    layer.bind::<EditorSelect>().action::<ShrinkSelection>().keys("Alt+i");
    layer.bind::<EditorSelect>().action::<ShrinkSelection>().keys("Alt+Down");
    layer.bind::<EditorSelect>().action::<SelectNextSibling>().keys("Alt+n");
    layer.bind::<EditorSelect>().action::<ExtendParentNodeEnd>().keys("Alt+e");
    layer.bind::<EditorSelect>().action::<ExtendParentNodeStart>().keys("Alt+b");
    layer.bind::<EditorSelect>().action::<SelectNextSibling>().keys("Alt+Right");
    layer.bind::<EditorSelect>().action::<SelectPrevSibling>().keys("Alt+p");
    layer.bind::<EditorSelect>().action::<SelectPrevSibling>().keys("Alt+Left");

    layer.bind::<EditorSelect>().action::<DeleteSelection>().keys("d");
    layer.bind::<EditorSelect>().action::<DeleteSelectionNoYank>().keys("Alt+d");
    layer.bind::<EditorSelect>().action::<keydo_core_actions::Undo>().keys("u");
    layer.bind::<EditorSelect>().action::<keydo_core_actions::Redo>().keys("U");

    layer.bind::<EditorSelect>().action::<SwitchCase>().keys("~");
    layer.bind::<EditorSelect>().action::<SwitchToLowercase>().keys("`");
    layer.bind::<EditorSelect>().action::<SwitchToUppercase>().keys("Alt+`");
    layer.bind::<EditorSelect>().action::<IncrementNumber>().keys("Ctrl+a");
    layer.bind::<EditorSelect>().action::<DecrementNumber>().keys("Ctrl+x");
    layer.bind::<EditorSelect>().action::<IndentSelection>().keys(">");
    layer.bind::<EditorSelect>().action::<UnindentSelection>().keys("<");
    layer.bind::<EditorSelect>().action::<ReindentSelection>().keys("=");
    layer.bind::<EditorSelect>().action::<JoinSelections>().keys("J");
    layer.bind::<EditorSelect>().action::<JoinSelectionsSpace>().keys("Alt+J");
    layer.bind::<EditorSelect>().action::<ToggleComments>().keys("Ctrl+c");
    layer.bind::<EditorSelect>().action::<ToggleComments>().keys("Leader c");
    layer.bind::<EditorSelect>().action::<ToggleBlockComments>().keys("Leader C");
    layer.bind::<EditorSelect>().action::<ToggleLineComments>().keys("Leader Alt+c");
    layer.bind::<EditorSelect>().action::<ChangeSelection>().keys("c");
    layer.bind::<EditorSelect>().action::<ChangeSelectionNoYank>().keys("Alt+c");

    layer.bind::<EditorSelect>().action::<Yank>().keys("y");
    layer.bind::<EditorSelect>().action::<PasteAfter>().keys("p");
    layer.bind::<EditorSelect>().action::<PasteBefore>().keys("P");
    layer.bind::<EditorSelect>().action::<ReplaceWithYanked>().keys("R");
    layer.bind::<EditorSelect>().action::<YankToSystemClipboard>().keys("Leader y");
    layer.bind::<EditorSelect>().action::<PasteSystemClipboardAfter>().keys("Leader p");
    layer.bind::<EditorSelect>().action::<PasteSystemClipboardBefore>().keys("Leader P");
    layer.bind::<EditorSelect>().action::<ReplaceWithSystemClipboard>().keys("Leader R");
    layer.bind::<EditorSelect>().action::<CodeActions>().keys("Leader a");
    layer.bind::<EditorSelect>().action::<InsertBefore>().keys("i");
    layer.bind::<EditorSelect>().action::<AppendAfter>().keys("a");
    layer.bind::<EditorSelect>().action::<InsertAtLineStart>().keys("I");
    layer.bind::<EditorSelect>().action::<AppendAtLineEnd>().keys("A");
    layer.bind::<EditorSelect>().action::<OpenBelow>().keys("o");
    layer.bind::<EditorSelect>().action::<OpenAbove>().keys("O");

    // Movement keys stay available while inserting.
    layer.bind::<EditorInsert>().action::<MoveCharLeft>().keys("Left");
    layer.bind::<EditorInsert>().action::<MoveCharRight>().keys("Right");
    layer.bind::<EditorInsert>().action::<MoveLineUp>().keys("Up");
    layer.bind::<EditorInsert>().action::<MoveLineDown>().keys("Down");
    layer.bind::<EditorInsert>().action::<GotoLineStart>().keys("Home");
    layer.bind::<EditorInsert>().action::<GotoLineEndNewline>().keys("End");
    layer.bind::<EditorInsert>().action::<MovePageUp>().keys("PageUp");
    layer.bind::<EditorInsert>().action::<MovePageDown>().keys("PageDown");
    layer.bind::<EditorInsert>().action::<SmartTab>().keys("Tab");
    layer.bind::<EditorInsert>().action::<InsertTab>().keys("Shift+Tab");

    // The completion list, over insert mode while it is up. Esc is left to the editor: leaving
    // insert closes the list.
    layer.bind::<CompletionList>().action::<AcceptCompletion>().keys("Enter");
    for next in ["Tab", "Down", "Ctrl+n"] {
        layer.bind::<CompletionList>().action::<NextCompletion>().keys(next);
    }
    for prev in ["Shift+Tab", "Up", "Ctrl+p"] {
        layer.bind::<CompletionList>().action::<PrevCompletion>().keys(prev);
    }
    layer.bind::<CompletionList>().action::<CancelCompletion>().keys("Ctrl+e");

    // The hover panel, over the mode it was asked in; any other key goes to the editor.
    layer.bind::<HoverPopup>().action::<ScrollHoverDown>().keys("Ctrl+d");
    layer.bind::<HoverPopup>().action::<ScrollHoverUp>().keys("Ctrl+u");

    // A snippet's tabstops; a completion list mounted later lies over these, so Tab picks from it.
    layer.bind::<SnippetSession>().action::<NextTabstop>().keys("Tab");
    layer.bind::<SnippetSession>().action::<PrevTabstop>().keys("Shift+Tab");
}

#[cfg(test)]
mod test {
    use std::sync::Arc;

    use keydo_core::buffer::core::Buffer;
    use keydo_core::config::EditorConfig;
    use keydo_core::keymap::KeymapRegistry;
    use keydo_core::notification::Notification;
    use keydo_core::notification::UserNotification;
    use keydo_core::selection::Range;
    use keydo_core::test::runtime;
    use keydo_core::test::runtime::NoopDispatchSink;
    use keydo_core::test::runtime::Recorder;
    use keydo_core::test::runtime::Stage;
    use ropey::Rope;

    use super::*;

    fn normalized(text: &str, selection: Selection, mode: &'static str) -> Selection {
        let rope = Rope::from_str(text);
        HelixMovement::default().normalize_selection(selection, rope.slice(..), &ModeId::new(mode))
    }

    #[test]
    fn normal_and_select_mode_widen_a_bare_cursor_onto_its_grapheme() {
        for mode in [EditorNormal::ID, EditorSelect::ID] {
            assert_eq!(
                normalized("hello", Selection::point(1), mode).primary(),
                Range::new(1, 2),
                "{mode} draws a block cursor, so the block is what is selected",
            );
        }
    }

    #[test]
    fn insert_mode_leaves_the_caret_a_point() {
        // Insert-mode editing inserts at a position rather than replacing a range.
        assert_eq!(
            normalized("hello", Selection::point(1), EditorInsert::ID).primary(),
            Range::point(1),
        );
    }

    #[test]
    fn normalizing_leaves_a_real_selection_and_the_end_of_the_buffer_alone() {
        assert_eq!(
            normalized("hello", Selection::single(1, 4), EditorNormal::ID).primary(),
            Range::new(1, 4),
        );
        assert_eq!(
            normalized("hello", Selection::point(5), EditorNormal::ID).primary(),
            Range::point(5),
        );
    }

    fn stage(text: &str) -> Stage {
        let buffer = Buffer::builder().from_rope("shown", Rope::from(text)).build();
        stage_of(buffer.expect("a buffer"))
    }

    fn stage_of(buffer: Buffer) -> Stage {
        let mut keymaps = KeymapRegistry::new();
        install_default_keymap(keymaps.default_keys::<HelixMovementPlugin>());
        let env = runtime::env_with_movement(
            EditorConfig::default(),
            Arc::new(HelixMovementFactory),
            keymaps,
        );
        Stage::new(env, buffer, Arc::new(NoopDispatchSink))
    }

    /// The text and the part of it selected.
    fn shown(stage: &mut Stage) -> (String, String) {
        stage.act(|editor: &mut Editor, _| {
            let text = editor.document().buffer().read().rope().to_string();
            let range = editor.document().selection().primary();
            let selected = text.chars().skip(range.from()).take(range.len()).collect();
            (text, selected)
        })
    }

    /// The text selected after pressing `keys` at the start of `text`.
    fn selected_after(text: &str, keys: &str) -> String {
        let mut stage = stage(text);
        stage.press(keys);
        shown(&mut stage).1
    }

    fn text_after(text: &str, keys: &str) -> String {
        let mut stage = stage(text);
        stage.press(keys);
        shown(&mut stage).0
    }

    #[test]
    fn a_count_selects_that_many_lines() {
        let text = "one\ntwo\nthree\nfour\nfive\n";

        assert_eq!(selected_after(text, "x"), "one\n");
        assert_eq!(selected_after(text, "3 x"), "one\ntwo\nthree\n");
        assert_eq!(selected_after(text, "x 2 x"), "one\ntwo\nthree\n");
        assert_eq!(selected_after(text, "v 3 x"), "one\ntwo\nthree\n");
        assert_eq!(selected_after(text, "9 x"), text);
    }

    #[test]
    fn match_mode_selects_the_object_the_next_key_names() {
        let text = "call(one two, [three]) end\n\nnext\n";

        assert_eq!(selected_after(text, "f o m i w"), "one");
        assert_eq!(selected_after(text, "f o m a w"), "one ");
        assert_eq!(selected_after(text, "f o m i W"), "call(one");
        assert_eq!(selected_after(text, "f o m i ("), "one two, [three]");
        assert_eq!(selected_after(text, "f o m a )"), "(one two, [three])");
        assert_eq!(selected_after(text, "f h ; m i m"), "three");
        assert_eq!(selected_after(text, "f h ; 2 m i m"), "one two, [three]");
        assert_eq!(selected_after(text, "m i p"), "call(one two, [three]) end\n");
        assert_eq!(selected_after(text, "m a p"), "call(one two, [three]) end\n\n");
    }

    #[test]
    fn an_object_replaces_the_selection_in_select_mode() {
        assert_eq!(selected_after("one two three", "v w l m i w"), "two");
    }

    #[test]
    fn a_key_that_names_no_object_leaves_the_selection_and_ends_the_claim() {
        let text = "one two";
        assert_eq!(selected_after(text, "e m i Esc"), "one");
        assert_eq!(selected_after(text, "e m i z"), "one");
        assert_eq!(selected_after(text, "e m i z ;"), "e");
    }

    #[test]
    fn match_mode_adds_replaces_and_deletes_surrounding_pairs() {
        assert_eq!(text_after("one two", "e m s ("), "(one) two");
        assert_eq!(text_after("one two", "e m s *"), "*one* two");
        assert_eq!(text_after("one two", "e m s Enter"), "\none\n two");
        assert_eq!(text_after("(one) two", "l m r ( ["), "[one] two");
        assert_eq!(text_after("(one) two", "l m r m }"), "{one} two");
        assert_eq!(text_after("([one]) two", "f o ; 2 m d m"), "[one] two");
        assert_eq!(text_after("(one) two", "l m d )"), "one two");
    }

    #[test]
    fn replacing_a_pair_that_is_not_there_gives_the_next_key_back() {
        assert_eq!(text_after("one", "m r ( d"), "ne");
        assert_eq!(text_after("(one)", "l m r ( Esc d"), "(ne)");
    }

    #[test]
    fn a_pair_that_is_not_there_is_reported() {
        let mut keymaps = KeymapRegistry::new();
        install_default_keymap(keymaps.default_keys::<HelixMovementPlugin>());
        let env = runtime::env_with_movement(
            EditorConfig::default(),
            Arc::new(HelixMovementFactory),
            keymaps,
        );
        let sent = Arc::new(Recorder::default());
        let buffer = Buffer::builder().from_rope("shown", Rope::from("one (two)")).build();
        let mut stage = Stage::new(env, buffer.expect("a buffer"), sent.clone());

        stage.press("m d (");
        let none = Notification::warning("No surrounding pair found");
        assert_eq!(sent.take_events::<UserNotification>(), [none]);

        stage.act(|editor: &mut Editor, _| {
            let ranges = [Range::new(0, 1), Range::new(5, 6)].into_iter().collect();
            editor.set_selection(Selection::new(ranges, 0));
        });
        stage.press("m d (");
        let some = Notification::warning("No surrounding pair found for 1 of 2 selections");
        assert_eq!(sent.take_events::<UserNotification>(), [some]);
        assert_eq!(shown(&mut stage).0, "one two");
    }

    #[test]
    fn editing_a_surrounding_pair_leaves_select_mode() {
        for keys in ["v m s (", "v m d (", "v m r ( ["] {
            let mut stage = stage("(one)");
            stage.press("l");
            stage.press(keys);
            let mode = stage.act(|_: &mut Editor, ctx| ctx.mode());
            assert_eq!(mode, ModeId::of::<EditorNormal>(), "{keys}");
        }
    }

    #[test]
    fn comments_are_toggled_in_the_buffers_language() {
        let runtime = stage("").env().live_config().load().runtime.clone();
        let languages = runtime.languages();
        let rust = languages.language_for_name("rust").expect("a built-in language");
        for (keys, expected) in
            [("Ctrl+c", "// let a;"), ("v e Ctrl+c", "// let a;"), ("Ctrl+c Ctrl+c", "let a;")]
        {
            let buffer = Buffer::builder().from_rope("shown", Rope::from("let a;"));
            let buffer = buffer.with_language(rust).with_languages(languages).build();
            let mut stage = stage_of(buffer.expect("a buffer"));
            stage.press(keys);
            assert_eq!(shown(&mut stage).0, expected, "{keys}");
        }
    }

    #[test]
    fn a_cursor_is_added_on_the_next_or_previous_line() {
        assert_eq!(text_after("ab\nab\nab\nab", "l 2 C d"), "a\na\na\nab");
        assert_eq!(text_after("ab\nab\nab", "G Alt+C d"), "ab\nb\nb");
        assert_eq!(text_after("ab\nab", "v C d"), "b\nb");
    }

    /// Every default binding parses (`KeySequence`'s `From<&str>` panics on
    /// a malformed chord) and no two bindings in the same scope claim the
    /// same key sequence.
    #[test]
    fn default_keymap_installs_without_conflicts() {
        let mut keymaps = KeymapRegistry::new();
        install_default_keymap(keymaps.default_keys::<HelixMovementPlugin>());

        let layer = &keymaps.layers()[0];
        assert!(!layer.bindings().is_empty());

        let mut seen = std::collections::HashSet::new();
        for binding in layer.bindings() {
            assert!(
                seen.insert((binding.scope, format!("{:?}", binding.sequence))),
                "duplicate binding for {:?} in {:?}",
                binding.sequence,
                binding.scope,
            );
        }
    }
}
