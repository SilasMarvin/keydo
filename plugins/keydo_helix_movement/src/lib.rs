//! Helix-style modal editing: select first, then act on the selection, in normal, select and
//! insert modes.
//!
//! Give the editor [`HelixMovementFactory`] and add [`HelixMovementPlugin`] with the plugins it
//! requires. The keys are in [`install_default_keymap`], and any of them can be bound again in a
//! layer above. The motions and text objects behind them are in [`motion`] and [`textobject`],
//! for actions of your own.

use keydo_buffer_search::BufferSearchPlugin;
use keydo_command_palette::CommandPalettePlugin;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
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
use keydo_types::CursorStyle;
use ropey::RopeSlice;

use crate::actions::FinishInsert;

pub mod actions;
mod last_insert;
mod last_motion;
pub mod motion;
pub mod textobject;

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
    type Requires =
        (CoreActionsPlugin, JumpListPlugin, LspPlugin, BufferSearchPlugin, CommandPalettePlugin);

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        // The movement factory lives in GlobalConfig, which is frozen before
        // plugins load; warn if the user forgot to install it.
        let default_mode = registrar.config().editor_movement.default_mode();
        if default_mode != ModeId::of::<EditorNormal>() {
            tracing::warn!(
                "GlobalConfig::editor_movement starts in {default_mode}, not \
                 HelixMovementFactory's mode, so insert mode will not work as expected"
            );
        }

        install_default_keymap(registrar.default_keys());
        add_aliases(registrar);
        registrar.on::<ModeChanged>().call(Self::on_mode_changed);
        Ok(())
    }
}

impl HelixMovementPlugin {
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
fn add_aliases(registrar: &mut PluginRegistrar<'_, HelixMovementPlugin>) {
    registrar.alias::<SaveBuffer, _>("w");
    registrar.alias::<SaveBuffer, _>("w!");
    registrar.alias::<SaveAllBuffers, _>("wa");
    registrar.alias::<SaveAndCloseWindow, _>("wq");
    registrar.alias::<SaveAndCloseWindow, _>("wq!");
    registrar.alias::<SaveAndCloseWindow, _>("x");
    registrar.alias::<CloseWindow, _>("q");
    registrar.alias::<CloseWindow, _>("q!");
}

/// Binds the default keys in `layer`. [`HelixMovementPlugin`] calls it.
pub fn install_default_keymap(layer: &mut KeymapLayer) {
    use actions::*;
    use keydo_buffer_search::AddCursorAtNextMatch;
    use keydo_buffer_search::AddCursorAtPrevMatch;
    use keydo_buffer_search::GotoNextMatch;
    use keydo_buffer_search::GotoPrevMatch;
    use keydo_buffer_search::KeepMatchingSelections;
    use keydo_buffer_search::OpenSearch;
    use keydo_buffer_search::OpenSearchBackward;
    use keydo_buffer_search::RemoveMatchingSelections;
    use keydo_buffer_search::SelectRegexMatchesInSelection;
    use keydo_buffer_search::SplitSelectionOnRegex;
    use keydo_buffer_search::UseSelectionForSearch;
    use keydo_buffer_search::UseSelectionForSearchWithoutWordBoundaries;
    use keydo_clipboard::PasteAfter;
    use keydo_clipboard::PasteBefore;
    use keydo_clipboard::PasteSystemClipboardAfter;
    use keydo_clipboard::PasteSystemClipboardBefore;
    use keydo_clipboard::ReplaceWithSystemClipboard;
    use keydo_clipboard::ReplaceWithYankedText;
    use keydo_clipboard::Yank;
    use keydo_clipboard::YankToSystemClipboard;
    use keydo_command_palette::OpenCommandPalette;
    use keydo_core_actions::GotoFile;
    use keydo_core_actions::GotoLastAccessedBuffer;
    use keydo_core_actions::GotoLastEditedBuffer;
    use keydo_core_actions::GotoNextBuffer;
    use keydo_core_actions::GotoPrevBuffer;
    use keydo_core_actions::ToggleBlockComments;
    use keydo_core_actions::ToggleComments;
    use keydo_core_actions::ToggleLineComments;
    use keydo_core_actions::indent::InsertTab;
    use keydo_core_actions::indent::ReindentSelection;
    use keydo_core_actions::indent::SmartTab;
    use keydo_flash::actions::ExtendToWord;
    use keydo_flash::actions::JumpToWord;
    use keydo_jump_list::actions::AddJump;
    use keydo_jump_list::actions::JumpBackward;
    use keydo_jump_list::actions::JumpForward;
    use keydo_jump_list::picker::OpenJumpList;
    use keydo_lsp::GotoFirstDiagnostic;
    use keydo_lsp::GotoLastDiagnostic;
    use keydo_lsp::GotoNextDiagnostic;
    use keydo_lsp::GotoPrevDiagnostic;
    use keydo_lsp::code_action::OpenCodeActions;
    use keydo_lsp::completion::AcceptCompletion;
    use keydo_lsp::completion::CancelCompletion;
    use keydo_lsp::completion::CompletionList;
    use keydo_lsp::completion::NextCompletion;
    use keydo_lsp::completion::PrevCompletion;
    use keydo_lsp::goto::GotoDeclaration;
    use keydo_lsp::goto::GotoDefinition;
    use keydo_lsp::goto::GotoImplementation;
    use keydo_lsp::goto::GotoTypeDefinition;
    use keydo_lsp::hover::Hover;
    use keydo_lsp::hover::HoverPopup;
    use keydo_lsp::hover::ScrollHoverDown;
    use keydo_lsp::hover::ScrollHoverUp;
    use keydo_lsp::references::FindReferences;
    use keydo_lsp::rename::RenameSymbol;
    use keydo_lsp::symbol::OpenDocumentSymbols;
    use keydo_lsp::symbol::OpenWorkspaceSymbols;
    use keydo_snippet::session::GotoNextTabstop;
    use keydo_snippet::session::GotoPrevTabstop;
    use keydo_snippet::session::SnippetSession;

    layer.bind::<EditorNormal>().action::<OpenCommandPalette>().keys(":");
    layer.bind::<EditorSelect>().action::<OpenCommandPalette>().keys(":");

    // Search.
    layer.bind::<EditorNormal>().action::<OpenSearch>().keys("/");
    layer.bind::<EditorNormal>().action::<OpenSearchBackward>().keys("?");
    layer.bind::<EditorNormal>().action::<GotoNextMatch>().keys("n");
    layer.bind::<EditorNormal>().action::<GotoPrevMatch>().keys("N");

    layer.bind::<EditorSelect>().action::<OpenSearch>().keys("/");
    layer.bind::<EditorSelect>().action::<OpenSearchBackward>().keys("?");
    layer.bind::<EditorSelect>().action::<AddCursorAtNextMatch>().keys("n");
    layer.bind::<EditorSelect>().action::<AddCursorAtPrevMatch>().keys("N");

    // Multi-cursor regex transforms (normal and select mode).
    layer.bind::<EditorNormal>().action::<SelectRegexMatchesInSelection>().keys("s");
    layer.bind::<EditorNormal>().action::<SplitSelectionOnRegex>().keys("S");
    layer.bind::<EditorNormal>().action::<KeepMatchingSelections>().keys("K");
    layer.bind::<EditorNormal>().action::<RemoveMatchingSelections>().keys("Alt+K");

    layer.bind::<EditorSelect>().action::<SelectRegexMatchesInSelection>().keys("s");
    layer.bind::<EditorSelect>().action::<SplitSelectionOnRegex>().keys("S");
    layer.bind::<EditorSelect>().action::<KeepMatchingSelections>().keys("K");
    layer.bind::<EditorSelect>().action::<RemoveMatchingSelections>().keys("Alt+K");

    // Search the current selection.
    layer.bind::<EditorNormal>().action::<UseSelectionForSearch>().keys("*");
    layer
        .bind::<EditorNormal>()
        .action::<UseSelectionForSearchWithoutWordBoundaries>()
        .keys("Alt+*");
    layer.bind::<EditorSelect>().action::<UseSelectionForSearch>().keys("*");
    layer
        .bind::<EditorSelect>()
        .action::<UseSelectionForSearchWithoutWordBoundaries>()
        .keys("Alt+*");

    // Movement: chars and lines.
    layer.bind::<EditorNormal>().action::<MoveCharLeft>().keys("h");
    layer.bind::<EditorNormal>().action::<MoveCharLeft>().keys("Left");
    layer.bind::<EditorNormal>().action::<MoveCharRight>().keys("l");
    layer.bind::<EditorNormal>().action::<MoveCharRight>().keys("Right");
    layer.bind::<EditorNormal>().action::<MoveUpVisualLine>().keys("k");
    layer.bind::<EditorNormal>().action::<MoveUpVisualLine>().keys("Up");
    layer.bind::<EditorNormal>().action::<MoveDownVisualLine>().keys("j");
    layer.bind::<EditorNormal>().action::<MoveDownVisualLine>().keys("Down");

    // Movement: words.
    layer.bind::<EditorNormal>().action::<MoveToNextWordStart>().keys("w");
    layer.bind::<EditorNormal>().action::<MoveToPrevWordStart>().keys("b");
    layer.bind::<EditorNormal>().action::<MoveToNextWordEnd>().keys("e");
    layer.bind::<EditorNormal>().action::<MoveToNextLongWordStart>().keys("W");
    layer.bind::<EditorNormal>().action::<MoveToPrevLongWordStart>().keys("B");
    layer.bind::<EditorNormal>().action::<MoveToNextLongWordEnd>().keys("E");

    // Goto: lines and the document. The rest are in the `g` group.
    layer.bind::<EditorNormal>().action::<GotoLineStart>().keys("Home");
    layer.bind::<EditorNormal>().action::<GotoLineEnd>().keys("End");
    layer.bind::<EditorNormal>().action::<GotoLine>().keys("G");

    // Jump list. Tab is Ctrl+i to a terminal that cannot tell them apart.
    layer.bind::<EditorNormal>().action::<JumpBackward>().keys("Ctrl+o");
    layer.bind::<EditorNormal>().action::<JumpForward>().keys("Ctrl+i");
    layer.bind::<EditorNormal>().action::<JumpForward>().keys("Tab");
    layer.bind::<EditorNormal>().action::<AddJump>().keys("Ctrl+s");
    layer.bind::<EditorNormal>().action::<OpenJumpList>().keys("Leader j");

    // Find/till char: the next key is the target.
    layer.bind::<EditorNormal>().action::<FindNextChar>().keys("f");
    layer.bind::<EditorNormal>().action::<FindPrevChar>().keys("F");
    layer.bind::<EditorNormal>().action::<FindTillNextChar>().keys("t");
    layer.bind::<EditorNormal>().action::<FindTillPrevChar>().keys("T");
    layer.bind::<EditorNormal>().action::<RepeatLastMotion>().keys("Alt+.");

    // Replace char
    layer.bind::<EditorNormal>().action::<ReplaceChar>().keys("r");

    // Movement: pages.
    layer.bind::<EditorNormal>().action::<MoveHalfPageUp>().keys("Ctrl+u");
    layer.bind::<EditorNormal>().action::<MoveHalfPageDown>().keys("Ctrl+d");
    layer.bind::<EditorNormal>().action::<MovePageUp>().keys("Ctrl+b");
    layer.bind::<EditorNormal>().action::<MovePageUp>().keys("PageUp");
    layer.bind::<EditorNormal>().action::<MovePageDown>().keys("Ctrl+f");
    layer.bind::<EditorNormal>().action::<MovePageDown>().keys("PageDown");

    // Selection manipulation.
    layer.bind::<EditorNormal>().action::<ExpandLineSelection>().keys("x");
    layer.bind::<EditorNormal>().action::<ExtendToLineBounds>().keys("X");
    layer.bind::<EditorNormal>().action::<ShrinkToLineBounds>().keys("Alt+x");
    layer.bind::<EditorNormal>().action::<CollapseSelection>().keys(";");
    layer.bind::<EditorNormal>().action::<FlipSelections>().keys("Alt+;");
    layer.bind::<EditorNormal>().action::<EnsureSelectionsForward>().keys("Alt+:");
    layer.bind::<EditorNormal>().action::<SelectAll>().keys("%");
    layer.bind::<EditorNormal>().action::<TrimSelections>().keys("_");
    layer.bind::<EditorNormal>().action::<KeepPrimarySelection>().keys(",");
    layer.bind::<EditorNormal>().action::<AddSelectionOnNextLine>().keys("C");
    layer.bind::<EditorNormal>().action::<AddSelectionOnPrevLine>().keys("Alt+C");
    layer.bind::<EditorNormal>().action::<RemovePrimarySelection>().keys("Alt+,");
    layer.bind::<EditorNormal>().action::<RotateSelectionsBackward>().keys("(");
    layer.bind::<EditorNormal>().action::<RotateSelectionsForward>().keys(")");
    layer.bind::<EditorNormal>().action::<MergeSelections>().keys("Alt+-");
    layer.bind::<EditorNormal>().action::<MergeConsecutiveSelections>().keys("Alt+_");
    layer.bind::<EditorNormal>().action::<SplitSelectionOnNewlines>().keys("Alt+s");

    // Syntax-tree selection.
    layer.bind::<EditorNormal>().action::<ExpandSelection>().keys("Alt+o");
    layer.bind::<EditorNormal>().action::<ExpandSelection>().keys("Alt+Up");
    layer.bind::<EditorNormal>().action::<ShrinkSelection>().keys("Alt+i");
    layer.bind::<EditorNormal>().action::<ShrinkSelection>().keys("Alt+Down");
    layer.bind::<EditorNormal>().action::<SelectNextSibling>().keys("Alt+n");
    layer.bind::<EditorNormal>().action::<MoveToParentNodeEnd>().keys("Alt+e");
    layer.bind::<EditorNormal>().action::<MoveToParentNodeStart>().keys("Alt+b");
    layer.bind::<EditorNormal>().action::<SelectNextSibling>().keys("Alt+Right");
    layer.bind::<EditorNormal>().action::<SelectPrevSibling>().keys("Alt+p");
    layer.bind::<EditorNormal>().action::<SelectPrevSibling>().keys("Alt+Left");

    // Edits.
    layer.bind::<EditorNormal>().action::<DeleteSelection>().keys("d");
    layer.bind::<EditorNormal>().action::<DeleteSelectionWithoutYanking>().keys("Alt+d");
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
    layer.bind::<EditorNormal>().action::<JoinLines>().keys("J");
    layer.bind::<EditorNormal>().action::<JoinLinesAndSelectSpaces>().keys("Alt+J");
    layer.bind::<EditorNormal>().action::<ToggleComments>().keys("Ctrl+c");
    layer.bind::<EditorNormal>().action::<ToggleComments>().keys("Leader c");
    layer.bind::<EditorNormal>().action::<ToggleBlockComments>().keys("Leader C");
    layer.bind::<EditorNormal>().action::<ToggleLineComments>().keys("Leader Alt+c");

    // Yank and paste: the bare keys use keydo's own register, the leader keys the system
    // clipboard.
    layer.bind::<EditorNormal>().action::<Yank>().keys("y");
    layer.bind::<EditorNormal>().action::<PasteAfter>().keys("p");
    layer.bind::<EditorNormal>().action::<PasteBefore>().keys("P");
    layer.bind::<EditorNormal>().action::<ReplaceWithYankedText>().keys("R");
    layer.bind::<EditorNormal>().action::<YankToSystemClipboard>().keys("Leader y");
    layer.bind::<EditorNormal>().action::<PasteSystemClipboardAfter>().keys("Leader p");
    layer.bind::<EditorNormal>().action::<PasteSystemClipboardBefore>().keys("Leader P");
    layer.bind::<EditorNormal>().action::<ReplaceWithSystemClipboard>().keys("Leader R");

    // Language server.
    layer.bind::<EditorNormal>().action::<Hover>().keys("Leader k");
    layer.bind::<EditorNormal>().action::<RenameSymbol>().keys("Leader r");
    layer.bind::<EditorNormal>().action::<OpenCodeActions>().keys("Leader a");
    layer.bind::<EditorNormal>().action::<OpenDocumentSymbols>().keys("Leader s");
    layer.bind::<EditorNormal>().action::<OpenWorkspaceSymbols>().keys("Leader S");

    // Groups: the keys behind each prefix.
    let mut goto = layer.group::<EditorNormal>("g").title("Goto");
    goto.action::<GotoLineStart>().keys("h");
    goto.action::<GotoLineEnd>().keys("l");
    goto.action::<GotoFirstNonWhitespace>().keys("s");
    goto.action::<GotoFileStart>().keys("g");
    goto.action::<GotoLastLine>().keys("e");
    goto.action::<GotoColumn>().keys("|");
    // Textual lines, where bare `j` and `k` move by visual ones.
    goto.action::<MoveDownLine>().title("Go to Line Below").keys("j");
    goto.action::<MoveUpLine>().title("Go to Line Above").keys("k");
    goto.action::<GotoWindowTop>().keys("t");
    goto.action::<GotoWindowCenter>().keys("c");
    goto.action::<GotoWindowBottom>().keys("b");
    goto.action::<JumpToWord>().keys("w");
    goto.action::<GotoLastEdit>().keys(".");
    goto.action::<GotoDefinition>().keys("d");
    goto.action::<GotoDeclaration>().keys("D");
    goto.action::<GotoTypeDefinition>().keys("y");
    goto.action::<GotoImplementation>().keys("i");
    goto.action::<FindReferences>().keys("r");
    goto.action::<GotoFile>().keys("f");
    goto.action::<GotoLastAccessedBuffer>().keys("a");
    goto.action::<GotoLastEditedBuffer>().keys("m");
    goto.action::<GotoNextBuffer>().keys("n");
    goto.action::<GotoPrevBuffer>().keys("p");

    let mut matching = layer.group::<EditorNormal>("m").title("Match");
    matching.action::<GotoMatchingBracket>().keys("m");
    matching.action::<SelectInsideTextObject>().keys("i");
    matching.action::<SelectAroundTextObject>().keys("a");
    matching.action::<SurroundSelection>().keys("s");
    matching.action::<ReplaceSurroundingPair>().keys("r");
    matching.action::<DeleteSurroundingPair>().keys("d");

    let mut view = layer.group::<EditorNormal>("z").title("View");
    view.action::<AlignViewCenter>().keys("z");
    view.action::<AlignViewCenter>().keys("c");
    view.action::<AlignViewTop>().keys("t");
    view.action::<AlignViewBottom>().keys("b");
    view.action::<CenterCursorColumn>().keys("m");
    view.action::<ScrollDown>().keys("j");
    view.action::<ScrollDown>().keys("Down");
    view.action::<ScrollUp>().keys("k");
    view.action::<ScrollUp>().keys("Up");
    view.action::<MovePageUp>().keys("Ctrl+b");
    view.action::<MovePageUp>().keys("PageUp");
    view.action::<MovePageDown>().keys("Ctrl+f");
    view.action::<MovePageDown>().keys("PageDown");
    view.action::<MoveHalfPageUp>().keys("Ctrl+u");
    view.action::<MoveHalfPageDown>().keys("Ctrl+d");

    let mut next = layer.group::<EditorNormal>("]").title("Next");
    next.action::<MoveToNextParagraph>().keys("p");
    next.action::<GotoNextDiagnostic>().keys("d");
    next.action::<GotoLastDiagnostic>().keys("D");
    next.action::<GotoNextFunction>().keys("f");
    next.action::<GotoNextType>().keys("t");
    next.action::<GotoNextParameter>().keys("a");
    next.action::<GotoNextComment>().keys("c");
    next.action::<GotoNextTest>().keys("T");
    next.action::<GotoNextEntry>().keys("e");
    next.action::<GotoNextElement>().keys("x");
    next.action::<InsertNewlineBelow>().keys("Space");

    let mut previous = layer.group::<EditorNormal>("[").title("Previous");
    previous.action::<MoveToPrevParagraph>().keys("p");
    previous.action::<GotoPrevDiagnostic>().keys("d");
    previous.action::<GotoFirstDiagnostic>().keys("D");
    previous.action::<GotoPrevFunction>().keys("f");
    previous.action::<GotoPrevType>().keys("t");
    previous.action::<GotoPrevParameter>().keys("a");
    previous.action::<GotoPrevComment>().keys("c");
    previous.action::<GotoPrevTest>().keys("T");
    previous.action::<GotoPrevEntry>().keys("e");
    previous.action::<GotoPrevElement>().keys("x");
    previous.action::<InsertNewlineAbove>().keys("Space");

    // Mode changes.
    layer.bind::<EditorNormal>().action::<InsertBeforeSelection>().keys("i");
    layer.bind::<EditorNormal>().action::<ChangeSelection>().keys("c");
    layer.bind::<EditorNormal>().action::<RepeatLastInsert>().keys(".");
    layer.bind::<EditorNormal>().action::<ChangeSelectionWithoutYanking>().keys("Alt+c");
    layer.bind::<EditorNormal>().action::<AppendAfterSelection>().keys("a");
    layer.bind::<EditorNormal>().action::<InsertAtLineStart>().keys("I");
    layer.bind::<EditorNormal>().action::<AppendAtLineEnd>().keys("A");
    layer.bind::<EditorNormal>().action::<OpenLineBelow>().keys("o");
    layer.bind::<EditorNormal>().action::<OpenLineAbove>().keys("O");
    layer.bind::<EditorNormal>().action::<EnterSelectMode>().keys("v");
    layer.bind::<EditorInsert>().action::<ExitInsertMode>().keys("Esc");

    // Select mode: the same motions, but they extend the selection.
    layer.bind::<EditorSelect>().action::<ExitSelectMode>().keys("v");
    layer.bind::<EditorSelect>().action::<ExitSelectMode>().keys("Esc");

    layer.bind::<EditorSelect>().action::<ExtendCharLeft>().keys("h");
    layer.bind::<EditorSelect>().action::<ExtendCharLeft>().keys("Left");
    layer.bind::<EditorSelect>().action::<ExtendCharRight>().keys("l");
    layer.bind::<EditorSelect>().action::<ExtendCharRight>().keys("Right");
    layer.bind::<EditorSelect>().action::<ExtendUpVisualLine>().keys("k");
    layer.bind::<EditorSelect>().action::<ExtendUpVisualLine>().keys("Up");
    layer.bind::<EditorSelect>().action::<ExtendDownVisualLine>().keys("j");
    layer.bind::<EditorSelect>().action::<ExtendDownVisualLine>().keys("Down");

    layer.bind::<EditorSelect>().action::<ExtendToNextWordStart>().keys("w");
    layer.bind::<EditorSelect>().action::<ExtendToPrevWordStart>().keys("b");
    layer.bind::<EditorSelect>().action::<ExtendToNextWordEnd>().keys("e");
    layer.bind::<EditorSelect>().action::<ExtendToNextLongWordStart>().keys("W");
    layer.bind::<EditorSelect>().action::<ExtendToPrevLongWordStart>().keys("B");
    layer.bind::<EditorSelect>().action::<ExtendToNextLongWordEnd>().keys("E");

    // Find/till char: the same, but extend the selection.
    layer.bind::<EditorSelect>().action::<ExtendToNextChar>().keys("f");
    layer.bind::<EditorSelect>().action::<ExtendToPrevChar>().keys("F");
    layer.bind::<EditorSelect>().action::<ExtendTillNextChar>().keys("t");
    layer.bind::<EditorSelect>().action::<ExtendTillPrevChar>().keys("T");
    layer.bind::<EditorSelect>().action::<RepeatLastMotion>().keys("Alt+.");

    // Replace char
    layer.bind::<EditorSelect>().action::<ReplaceChar>().keys("r");

    layer.bind::<EditorSelect>().action::<ExtendToLineStart>().keys("Home");
    layer.bind::<EditorSelect>().action::<ExtendToLineEnd>().keys("End");
    layer.bind::<EditorSelect>().action::<ExtendToLine>().keys("G");
    layer.bind::<EditorSelect>().action::<JumpBackward>().keys("Ctrl+o");
    layer.bind::<EditorSelect>().action::<JumpForward>().keys("Ctrl+i");
    layer.bind::<EditorSelect>().action::<JumpForward>().keys("Tab");
    layer.bind::<EditorSelect>().action::<AddJump>().keys("Ctrl+s");

    layer.bind::<EditorSelect>().action::<ExtendHalfPageUp>().keys("Ctrl+u");
    layer.bind::<EditorSelect>().action::<ExtendHalfPageDown>().keys("Ctrl+d");
    layer.bind::<EditorSelect>().action::<ExtendPageUp>().keys("Ctrl+b");
    layer.bind::<EditorSelect>().action::<ExtendPageUp>().keys("PageUp");
    layer.bind::<EditorSelect>().action::<ExtendPageDown>().keys("Ctrl+f");
    layer.bind::<EditorSelect>().action::<ExtendPageDown>().keys("PageDown");

    layer.bind::<EditorSelect>().action::<ExpandLineSelection>().keys("x");
    layer.bind::<EditorSelect>().action::<ExtendToLineBounds>().keys("X");
    layer.bind::<EditorSelect>().action::<ShrinkToLineBounds>().keys("Alt+x");
    layer.bind::<EditorSelect>().action::<CollapseSelection>().keys(";");
    layer.bind::<EditorSelect>().action::<FlipSelections>().keys("Alt+;");
    layer.bind::<EditorSelect>().action::<EnsureSelectionsForward>().keys("Alt+:");
    layer.bind::<EditorSelect>().action::<SelectAll>().keys("%");
    layer.bind::<EditorSelect>().action::<TrimSelections>().keys("_");
    layer.bind::<EditorSelect>().action::<KeepPrimarySelection>().keys(",");
    layer.bind::<EditorSelect>().action::<AddSelectionOnNextLine>().keys("C");
    layer.bind::<EditorSelect>().action::<AddSelectionOnPrevLine>().keys("Alt+C");
    layer.bind::<EditorSelect>().action::<RemovePrimarySelection>().keys("Alt+,");
    layer.bind::<EditorSelect>().action::<RotateSelectionsBackward>().keys("(");
    layer.bind::<EditorSelect>().action::<RotateSelectionsForward>().keys(")");
    layer.bind::<EditorSelect>().action::<MergeSelections>().keys("Alt+-");
    layer.bind::<EditorSelect>().action::<MergeConsecutiveSelections>().keys("Alt+_");
    layer.bind::<EditorSelect>().action::<SplitSelectionOnNewlines>().keys("Alt+s");

    layer.bind::<EditorSelect>().action::<ExpandSelection>().keys("Alt+o");
    layer.bind::<EditorSelect>().action::<ExpandSelection>().keys("Alt+Up");
    layer.bind::<EditorSelect>().action::<ShrinkSelection>().keys("Alt+i");
    layer.bind::<EditorSelect>().action::<ShrinkSelection>().keys("Alt+Down");
    layer.bind::<EditorSelect>().action::<SelectNextSibling>().keys("Alt+n");
    layer.bind::<EditorSelect>().action::<ExtendToParentNodeEnd>().keys("Alt+e");
    layer.bind::<EditorSelect>().action::<ExtendToParentNodeStart>().keys("Alt+b");
    layer.bind::<EditorSelect>().action::<SelectNextSibling>().keys("Alt+Right");
    layer.bind::<EditorSelect>().action::<SelectPrevSibling>().keys("Alt+p");
    layer.bind::<EditorSelect>().action::<SelectPrevSibling>().keys("Alt+Left");

    layer.bind::<EditorSelect>().action::<DeleteSelection>().keys("d");
    layer.bind::<EditorSelect>().action::<DeleteSelectionWithoutYanking>().keys("Alt+d");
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
    layer.bind::<EditorSelect>().action::<JoinLines>().keys("J");
    layer.bind::<EditorSelect>().action::<JoinLinesAndSelectSpaces>().keys("Alt+J");
    layer.bind::<EditorSelect>().action::<ToggleComments>().keys("Ctrl+c");
    layer.bind::<EditorSelect>().action::<ToggleComments>().keys("Leader c");
    layer.bind::<EditorSelect>().action::<ToggleBlockComments>().keys("Leader C");
    layer.bind::<EditorSelect>().action::<ToggleLineComments>().keys("Leader Alt+c");
    layer.bind::<EditorSelect>().action::<ChangeSelection>().keys("c");
    layer.bind::<EditorSelect>().action::<RepeatLastInsert>().keys(".");
    layer.bind::<EditorSelect>().action::<ChangeSelectionWithoutYanking>().keys("Alt+c");

    layer.bind::<EditorSelect>().action::<Yank>().keys("y");
    layer.bind::<EditorSelect>().action::<PasteAfter>().keys("p");
    layer.bind::<EditorSelect>().action::<PasteBefore>().keys("P");
    layer.bind::<EditorSelect>().action::<ReplaceWithYankedText>().keys("R");
    layer.bind::<EditorSelect>().action::<YankToSystemClipboard>().keys("Leader y");
    layer.bind::<EditorSelect>().action::<PasteSystemClipboardAfter>().keys("Leader p");
    layer.bind::<EditorSelect>().action::<PasteSystemClipboardBefore>().keys("Leader P");
    layer.bind::<EditorSelect>().action::<ReplaceWithSystemClipboard>().keys("Leader R");
    layer.bind::<EditorSelect>().action::<OpenCodeActions>().keys("Leader a");
    layer.bind::<EditorSelect>().action::<InsertBeforeSelection>().keys("i");
    layer.bind::<EditorSelect>().action::<AppendAfterSelection>().keys("a");
    layer.bind::<EditorSelect>().action::<InsertAtLineStart>().keys("I");
    layer.bind::<EditorSelect>().action::<AppendAtLineEnd>().keys("A");
    layer.bind::<EditorSelect>().action::<OpenLineBelow>().keys("o");
    layer.bind::<EditorSelect>().action::<OpenLineAbove>().keys("O");

    // The same groups, for select mode.
    let mut goto = layer.group::<EditorSelect>("g").title("Goto");
    goto.action::<ExtendToLineStart>().keys("h");
    goto.action::<ExtendToLineEnd>().keys("l");
    goto.action::<ExtendToFirstNonWhitespace>().keys("s");
    goto.action::<ExtendToFileStart>().keys("g");
    goto.action::<ExtendToLastLine>().keys("e");
    goto.action::<ExtendToColumn>().keys("|");
    goto.action::<ExtendDownLine>().keys("j");
    goto.action::<ExtendUpLine>().keys("k");
    goto.action::<ExtendToWindowTop>().keys("t");
    goto.action::<ExtendToWindowCenter>().keys("c");
    goto.action::<ExtendToWindowBottom>().keys("b");
    goto.action::<ExtendToWord>().keys("w");
    goto.action::<ExtendToLastEdit>().keys(".");
    goto.action::<GotoDefinition>().keys("d");
    goto.action::<GotoDeclaration>().keys("D");
    goto.action::<GotoTypeDefinition>().keys("y");
    goto.action::<GotoImplementation>().keys("i");
    goto.action::<FindReferences>().keys("r");
    goto.action::<GotoFile>().keys("f");
    goto.action::<GotoLastAccessedBuffer>().keys("a");
    goto.action::<GotoLastEditedBuffer>().keys("m");
    goto.action::<GotoNextBuffer>().keys("n");
    goto.action::<GotoPrevBuffer>().keys("p");

    let mut matching = layer.group::<EditorSelect>("m").title("Match");
    matching.action::<ExtendToMatchingBracket>().keys("m");
    matching.action::<SelectInsideTextObject>().keys("i");
    matching.action::<SelectAroundTextObject>().keys("a");
    matching.action::<SurroundSelection>().keys("s");
    matching.action::<ReplaceSurroundingPair>().keys("r");
    matching.action::<DeleteSurroundingPair>().keys("d");

    let mut view = layer.group::<EditorSelect>("z").title("View");
    view.action::<AlignViewCenter>().keys("z");
    view.action::<AlignViewCenter>().keys("c");
    view.action::<AlignViewTop>().keys("t");
    view.action::<AlignViewBottom>().keys("b");
    view.action::<CenterCursorColumn>().keys("m");
    view.action::<ExtendScrollDown>().keys("j");
    view.action::<ExtendScrollDown>().keys("Down");
    view.action::<ExtendScrollUp>().keys("k");
    view.action::<ExtendScrollUp>().keys("Up");
    view.action::<ExtendPageUp>().keys("Ctrl+b");
    view.action::<ExtendPageUp>().keys("PageUp");
    view.action::<ExtendPageDown>().keys("Ctrl+f");
    view.action::<ExtendPageDown>().keys("PageDown");
    view.action::<ExtendHalfPageUp>().keys("Ctrl+u");
    view.action::<ExtendHalfPageDown>().keys("Ctrl+d");

    let mut next = layer.group::<EditorSelect>("]").title("Next");
    next.action::<ExtendToNextParagraph>().keys("p");
    next.action::<GotoNextDiagnostic>().keys("d");
    next.action::<GotoLastDiagnostic>().keys("D");
    next.action::<ExtendToNextFunction>().keys("f");
    next.action::<ExtendToNextType>().keys("t");
    next.action::<ExtendToNextParameter>().keys("a");
    next.action::<ExtendToNextComment>().keys("c");
    next.action::<ExtendToNextTest>().keys("T");
    next.action::<ExtendToNextEntry>().keys("e");
    next.action::<ExtendToNextElement>().keys("x");
    next.action::<InsertNewlineBelow>().keys("Space");

    let mut previous = layer.group::<EditorSelect>("[").title("Previous");
    previous.action::<ExtendToPrevParagraph>().keys("p");
    previous.action::<GotoPrevDiagnostic>().keys("d");
    previous.action::<GotoFirstDiagnostic>().keys("D");
    previous.action::<ExtendToPrevFunction>().keys("f");
    previous.action::<ExtendToPrevType>().keys("t");
    previous.action::<ExtendToPrevParameter>().keys("a");
    previous.action::<ExtendToPrevComment>().keys("c");
    previous.action::<ExtendToPrevTest>().keys("T");
    previous.action::<ExtendToPrevEntry>().keys("e");
    previous.action::<ExtendToPrevElement>().keys("x");
    previous.action::<InsertNewlineAbove>().keys("Space");

    // Movement keys stay available while inserting.
    layer.bind::<EditorInsert>().action::<MoveCharLeft>().keys("Left");
    layer.bind::<EditorInsert>().action::<MoveCharRight>().keys("Right");
    layer.bind::<EditorInsert>().action::<MoveUpLine>().keys("Up");
    layer.bind::<EditorInsert>().action::<MoveDownLine>().keys("Down");
    layer.bind::<EditorInsert>().action::<GotoLineStart>().keys("Home");
    layer.bind::<EditorInsert>().action::<GotoLineBreak>().keys("End");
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
    layer.bind::<SnippetSession>().action::<GotoNextTabstop>().keys("Tab");
    layer.bind::<SnippetSession>().action::<GotoPrevTabstop>().keys("Shift+Tab");
}

#[cfg(test)]
mod tests;
