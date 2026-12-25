//! Helix-style modal movement for the keydo editor.
//!
//! This plugin provides:
//! - `EditorNormal`, `EditorSelect`, and `EditorInsert` modes for the editor widget.
//! - The motions and text objects behind them, for actions of your own: [`motion`] and
//!   [`textobject`].
//! - Widget actions for all of them.
//! - A default keymap layer with helix-style bindings (overridable by higher-priority user layers).
//! - [`HelixMovementFactory`], the `EditorMovement` provider that handles insert-mode text input
//!   and per-mode cursor styles.
//!
//! Install it by setting `GlobalConfig::editor_movement` to
//! `Arc::new(HelixMovementFactory)` and adding [`HelixMovementPlugin`] to the
//! builder.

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
mod test {
    use std::sync::Arc;

    use keydo_core::buffer::core::Buffer;
    use keydo_core::config::EditorConfig;
    use keydo_core::context::EngineEnv;
    use keydo_core::keymap::KeymapRegistry;
    use keydo_core::notification::Notification;
    use keydo_core::notification::UserNotification;
    use keydo_core::selection::Range;
    use keydo_core::test::engine;
    use keydo_core::test::engine::NoopDispatchSink;
    use keydo_core::test::engine::Plugged;
    use keydo_core::test::engine::Recorder;
    use keydo_core::test::engine::Stage;
    use keydo_core::test::skip_without_grammar;
    use ropey::Rope;

    use super::*;
    use crate::last_insert::finish_insert;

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

    fn environment() -> EngineEnv {
        let mut keymaps = KeymapRegistry::new();
        install_default_keymap(engine::default_keys::<HelixMovementPlugin>(&mut keymaps));
        engine::env_with_movement(EditorConfig::default(), Arc::new(HelixMovementFactory), keymaps)
    }

    fn stage_of(buffer: Buffer) -> Stage {
        Stage::new(environment(), buffer, Arc::new(NoopDispatchSink))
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

    /// The text after each of `steps`, with the plugin hearing of mode changes as in the server.
    fn texts_after(text: &str, steps: &[&str]) -> Vec<String> {
        let mut env = environment();
        let mut helix = Plugged::new(HelixMovementPlugin, &mut env);
        let sent = Arc::new(Recorder::default());
        let buffer = Buffer::builder().from_rope("shown", Rope::from(text)).build();
        let mut stage = Stage::new(env, buffer.expect("a buffer"), sent.clone());
        stage.settle();
        let press = |keys: &&str| {
            stage.press(keys);
            for change in sent.take_events::<ModeChanged>() {
                stage.deliver::<ModeChanged, _>(&mut helix, change);
            }
            if !sent.take_actions_of::<FinishInsert>().is_empty() {
                stage.act(finish_insert);
            }
            shown(&mut stage).0
        };
        steps.iter().map(press).collect()
    }

    #[test]
    fn the_last_insert_is_repeated_with_the_key_that_started_it() {
        for (text, steps, expected) in [
            ("ab ab", &["i x y Esc", "w w ."][..], "xyab xyab"),
            ("ab ab", &["i x y Esc", "."], "xyxyab ab"),
            ("\n\n", &["i a b Left c Esc", "j 2 ."], "acb\nacacbb\n"),
            ("one two", &["e a x Esc", "e ."], "onex twox"),
            ("ab\ncd\n", &["A x Esc", "j ."], "abx\ncdx\n"),
            ("ab\ncd\n", &["l I x Esc", "j ."], "xab\nxcd\n"),
            ("ab\n", &["o x Esc", "."], "ab\nx\nx\n"),
            ("ab\n", &["O x Esc", "."], "x\nx\nab\n"),
            ("one two", &["e c x Esc", "w w ."], "x x"),
            ("ab\n", &["2 o x Esc", "g g ,  ."], "ab\nx\nx\nx\n"),
            ("ab\n", &["i x Enter y Esc", "."], "x\nyx\nyab\n"),
            ("ab", &["A x y Backspace Esc", "."], "abxx"),
        ] {
            let texts = texts_after(text, steps);
            assert_eq!(texts.last().map(String::as_str), Some(expected), "{steps:?}");
        }
    }

    #[test]
    fn only_inserts_are_repeated() {
        assert_eq!(texts_after("abcd", &["."]), ["abcd"]);
        assert_eq!(texts_after("abcd", &["A x Esc", "g h d", "."]), ["abcdx", "bcdx", "bcdxx"]);
        assert_eq!(texts_after("abcd", &["A x Esc", "i Esc", "."]), ["abcdx"; 3]);
    }

    #[test]
    fn a_count_repeats_the_insert_that_many_times() {
        assert_eq!(texts_after("ab", &["A x Esc", "3 .", "u"]), ["abx", "abxxxx", "abx"]);
        assert_eq!(texts_after("abc", &["a x y Esc", "3 ."])[1], "axyxyxyxybc");
        let changed = texts_after("one two three four", &["e c x Esc", "w w 3 ."]);
        assert_eq!(changed[1], "x two xxxur");
        // Each time leaves insert mode, which empties the last line.
        let opened = texts_after("  a\n", &["o Enter x Enter Esc", "g g 2 ."]);
        let one_by_one = texts_after("  a\n", &["o Enter x Enter Esc", "g g .", "."]);
        assert_eq!(opened[1], one_by_one[2]);
    }

    #[test]
    fn an_insert_repeated_is_undone_at_once() {
        let steps = ["e c x Enter y Esc", "w w .", "u"];
        let texts = texts_after("one two", &steps);
        assert_eq!(texts[2], texts[0]);
        assert_ne!(texts[1], texts[0]);
    }

    #[test]
    fn an_insert_is_repeated_at_every_selection() {
        assert_eq!(texts_after("ab\nab\n", &["i x Esc", "g h C ."])[1], "xxab\nxab\n");
    }

    #[test]
    fn repeating_an_insert_leaves_select_mode() {
        let mut stage = stage("one two");
        stage.press("e c x Esc");
        stage.act(finish_insert);
        stage.press("w w v .");
        assert_eq!(shown(&mut stage).0, "x x");
        assert_eq!(stage.act(|_: &mut Editor, ctx| ctx.mode()), ModeId::of::<EditorNormal>());
    }

    #[test]
    fn typing_after_moving_away_is_repeated_on_its_own() {
        let texts = texts_after("ab\ncd\n", &["A x Down y Esc", "g g ."]);
        assert_eq!(texts, ["abx\ncdy\n", "yabx\ncdy\n"]);
    }

    #[test]
    fn a_counted_replace_stops_at_the_next_cursor() {
        assert_eq!(text_after("abc\nabc", "C 3 r z"), "zzz\nzzz");
        assert_eq!(text_after("ab\nabcdef", "C 5 r z"), "zzzzzzzzf");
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
    fn a_blank_line_added_below_leaves_the_cursor() {
        assert_eq!(text_after("\n\nb", "] Space i x"), "x\n\n\nb");
        assert_eq!(text_after("a\nb", "g l l ] Space i x"), "ax\n\nb");
        assert_eq!(selected_after("a\nb", "x ] Space"), "a\n");
    }

    #[test]
    fn the_last_edit_is_returned_to() {
        let text = "one\ntwo\nthree\nfour\n";
        let cursor = |keys: &str| {
            let mut stage = stage(text);
            stage.press(keys);
            stage.act(|editor: &mut Editor, _| {
                let buffer = editor.document().buffer().read();
                let text = buffer.rope().slice(..);
                let cursor = editor.document().selection().primary().cursor(text);
                let line = text.char_to_line(cursor);
                (line, cursor - text.line_to_char(line))
            })
        };

        assert_eq!(cursor("j l d g e g ."), (1, 1));
        assert_eq!(cursor("j l d g g x d g e g ."), (0, 0), "the latest of two");
        assert_eq!(cursor("j l d g g x d u g e g ."), (1, 0), "after what undo put back");
        assert_eq!(cursor("j j g ."), (2, 0), "nothing edited");
        assert_eq!(selected_after(text, "j x d g g v g ."), "one\nt");
    }

    #[test]
    fn the_last_edit_of_several_cursors_is_the_primary_ones() {
        let line = |keys: &str| {
            let mut stage = stage("aaaaaaaaaaaaaa\nbbbbbbbbbbbbbb\n");
            stage.press(keys);
            stage.act(|editor: &mut Editor, _| {
                let buffer = editor.document().buffer().read();
                editor.document().selection().primary().cursor_line(buffer.rope().slice(..))
            })
        };

        assert_eq!(line("C o Esc g g g ."), 3);
        assert_eq!(line("C o Esc u g g g ."), 1, "where undo took its line from");
        assert_eq!(line("C o Esc u U g g g ."), 3);
        assert_eq!(line("j g l Alt+C > g g g ."), 0, "a change away from its cursor");
        assert_eq!(line("j g l Alt+C > u g e g ."), 0);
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
    fn a_key_that_names_no_object_leaves_the_selection_and_ends_the_wait() {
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
        install_default_keymap(engine::default_keys::<HelixMovementPlugin>(&mut keymaps));
        let env = engine::env_with_movement(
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

    /// The heading and keys a menu would show after pressing `keys`, then its title for the rest.
    fn menu_after(keys: &str) -> Option<(String, Vec<String>)> {
        let mut stage = stage("(one) two");
        stage.press(keys);
        stage.read_only(|ctx| {
            let menu = ctx.key_continuations()?;
            let typed: Vec<String> = menu.typed.iter().map(ToString::to_string).collect();
            let heading = format!("{} > {}", typed.join(" "), menu.title.unwrap_or_default());
            let keys = menu.keys.iter().map(|key| key.chord.to_string());
            Some((heading, keys.chain(menu.other.map(|title| title.to_string())).collect()))
        })
    }

    #[test]
    fn an_action_that_takes_the_next_key_lists_its_choices() {
        for (keys, heading, choices) in [
            (
                "m i",
                "m i > Select Inside Text Object",
                "w W p f t a c T e x m ( [ { < \" ' ` Other Delimiter",
            ),
            (
                "v m a",
                "m a > Select Around Text Object",
                "w W p f t a c T e x m ( [ { < \" ' ` Other Delimiter",
            ),
            ("m s", "m s > Surround Selection", "( [ { < \" ' ` Enter Other Character"),
            ("m d", "m d > Delete Surrounding Pair", "m ( [ { < \" ' ` Other Character"),
            ("l m r", "m r > Replace Surrounding Pair", "m ( [ { < \" ' ` Other Character"),
            ("l m r (", "m r ( > Replace Surrounding Pair", "( [ { < \" ' ` Other Character"),
        ] {
            let (shown, listed) = menu_after(keys).unwrap_or_else(|| panic!("{keys} lists none"));
            assert_eq!((shown.as_str(), listed.join(" ").as_str()), (heading, choices), "{keys}");
        }
        for keys in ["m i w", "m i Esc", "l m r ( [", "f", "r"] {
            assert_eq!(menu_after(keys), None, "{keys}");
        }
    }

    #[test]
    fn an_action_keeps_its_count_and_keys_while_it_waits() {
        let pending_after = |keys| {
            let mut stage = stage("(one) two");
            stage.press(keys);
            stage.read_only(|ctx| ctx.pending_keys().to_string())
        };
        assert_eq!(pending_after("3 f"), "3f");
        assert_eq!(pending_after("l 1 m r ("), "1mr(");
        assert_eq!(pending_after("3 f o"), "");
        assert_eq!(selected_after("a b a b a b", "2 f b ;"), "b");
        assert_eq!(text_after("((one))", "3 l 2 m r ( ["), "[(one)]");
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

    const RUST: &str = "struct S;\n\nfn a(b: u8) { c(1, 2) }\n\nfn d() {}\n";

    /// A stage showing [`RUST`], or `None` when its grammar isn't built.
    fn rust_stage(sent: Arc<Recorder>) -> Option<Stage> {
        rust_stage_of(RUST, sent)
    }

    fn rust_stage_of(text: &str, sent: Arc<Recorder>) -> Option<Stage> {
        let mut keymaps = KeymapRegistry::new();
        install_default_keymap(engine::default_keys::<HelixMovementPlugin>(&mut keymaps));
        let env = engine::env_with_movement(
            EditorConfig::default(),
            Arc::new(HelixMovementFactory),
            keymaps,
        );
        let runtime = env.live_config().load().runtime.clone();
        let languages = runtime.languages();
        let rust = languages.language_for_name("rust").expect("a built-in language");
        let buffer = Buffer::builder().from_rope("shown", Rope::from(text));
        let buffer = buffer.with_language(rust).with_languages(languages).build();
        let buffer = buffer.expect("a buffer");
        if buffer.syntax().is_none() {
            skip_without_grammar("rust");
            return None;
        }
        Some(Stage::new(env, buffer, sent))
    }

    #[test]
    fn the_last_motion_is_repeated_with_its_count() {
        for (text, keys, expected) in [
            ("a.b.c.d.e", "Alt+.", "a"),
            ("a.b.c.d.e", "f . Alt+.", ".b."),
            ("a.b.c.d.e", "f . 2 Alt+.", ".c."),
            ("a.b.c.d.e", "2 f . Alt+.", ".c.d."),
            ("a.b.c.d.e", "f . w Alt+.", "b."),
            ("a.b.c.d.e", "f . 9 Alt+.", ".d."),
            ("a.b.c.d.e", "g l F . Alt+.", ".d."),
            ("a.b.c.d.e", "t . Alt+.", "b.c"),
            ("a.b.c.d.e", "g l T . Alt+.", "c.d"),
            ("a.b.c.d.e", "f . c z Esc . Alt+.", "b."),
            ("a.b.c.d.e", "f . v Alt+.", "a.b."),
            ("a.b.c.d.e", "v f . Esc Alt+.", ".b."),
            ("a\n\nb\n\nc\n\nd", "] p Alt+.", "b\n\n"),
            ("a\n\nb\n\nc\n\nd", "] p v Alt+.", "a\n\nb\n\n"),
            ("(a) (b)", "l m i ( g l h Alt+.", "b"),
        ] {
            assert_eq!(selected_after(text, keys), expected, "{keys}");
        }
    }

    #[test]
    fn the_last_syntax_motion_is_repeated() {
        for (keys, expected) in [
            ("] f Alt+.", "fn d() {}"),
            ("] f v Alt+.", "fn a(b: u8) { c(1, 2) }\n\nfn d() {}"),
            ("] a 2 Alt+.", "2"),
            ("2 ] a Alt+o Alt+.", "c(1, 2)"),
            ("2 ] a Alt+o Alt+. Alt+i Alt+.", "1,"),
        ] {
            let Some(mut stage) = rust_stage(Arc::default()) else { return };
            stage.press(keys);
            assert_eq!(shown(&mut stage).1, expected, "{keys}");
        }
    }

    #[test]
    fn a_motion_that_goes_nowhere_is_repeated_once() {
        let sent = Arc::new(Recorder::default());
        let Some(mut stage) = rust_stage(sent.clone()) else { return };
        stage.press("] x");
        sent.take_events::<UserNotification>();

        stage.press("9 Alt+.");

        assert_eq!(sent.take_events::<UserNotification>().len(), 1);
    }

    #[test]
    fn syntax_objects_are_selected_and_moved_between() {
        for (keys, expected) in [
            ("] f", "fn a(b: u8) { c(1, 2) }"),
            ("2 ] f", "fn d() {}"),
            ("2 ] f [ f", "fn a(b: u8) { c(1, 2) }"),
            ("] f m i f", "{ c(1, 2) }"),
            ("] a", "b: u8"),
            ("2 ] a", "1,"),
            ("2 ] a h m i a", "1"),
            ("] f v ] f", "fn a(b: u8) { c(1, 2) }\n\nfn d() {}"),
            ("] f v 2 ] a", "fn a(b: u8) { c(1, 2) }"),
            ("2 ] f ; v [ f", "fn a(b: u8) { c(1, 2) }\n\nfn d() {}"),
            ("2 ] f Ctrl+o", "s"),
        ] {
            let Some(mut stage) = rust_stage(Arc::default()) else { return };
            stage.press(keys);
            assert_eq!(shown(&mut stage).1, expected, "{keys}");
        }
    }

    #[test]
    fn matching_a_bracket_passes_over_one_in_a_string() {
        for (keys, from, to) in [("1 0 l m m", 14, 15), ("1 0 l v m m", 10, 15)] {
            let Some(mut stage) = rust_stage_of("fn f() { g(\")\") }", Arc::default()) else {
                return;
            };
            stage.press(keys);
            let range = stage.act(|editor: &mut Editor, _| editor.document().selection().primary());
            assert_eq!((range.from(), range.to()), (from, to), "{keys}");
        }
    }

    #[test]
    fn objects_the_language_does_not_mark_are_reported() {
        let sent = Arc::new(Recorder::default());
        let Some(mut stage) = rust_stage(Arc::clone(&sent)) else { return };
        for (keys, unmarked) in
            [("m i x", "the inside of elements"), ("m a x", "elements"), ("] x", "elements")]
        {
            stage.press(keys);
            assert_eq!(shown(&mut stage).1, "s");
            let message = format!("This language's queries don't mark {unmarked}");
            assert_eq!(sent.take_events::<UserNotification>(), [Notification::info(message)]);
        }
        stage.press("m i f");
        let sent = sent.take_events::<UserNotification>();
        assert!(sent.is_empty(), "Rust marks functions, though none is at the cursor: {sent:?}");
    }

    #[test]
    fn the_primary_selection_rotates_around_the_ends_and_can_be_removed() {
        let text = "ab\ncd\nef";
        for (keys, expected) in [
            ("2 C , r x", "ab\ncd\nxf"),
            ("2 C ) , r x", "xb\ncd\nef"),
            ("2 C ) ( , r x", "ab\ncd\nxf"),
            ("2 C ( , r x", "ab\nxd\nef"),
            ("2 C Alt+, r x", "xb\nxd\nef"),
            ("Alt+, r x", "xb\ncd\nef"),
        ] {
            assert_eq!(text_after(text, keys), expected, "{keys}");
        }
    }

    #[test]
    fn trimming_only_whitespace_leaves_the_cursor() {
        assert_eq!(text_after("a  b", "l v l _ r x"), "a xb");
        assert_eq!(text_after("a  b", "v 2 l _ r x"), "x  b");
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
        install_default_keymap(engine::default_keys::<HelixMovementPlugin>(&mut keymaps));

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
