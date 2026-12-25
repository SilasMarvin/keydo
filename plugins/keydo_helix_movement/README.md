# keydo_helix_movement

Helix-style modes and key bindings for Keydo.

Set `HelixMovementFactory` as the movement in `GlobalConfig` and add `HelixMovementPlugin` with the
plugins it requires. [Configuration](../../docs/guides/configuration.md#movement) covers this, and
how to bind your own keys or remove these.

The tables follow the layout of [Helix's keymap](https://docs.helix-editor.com/keymap.html).

- Keys in one cell separated by commas are alternatives. Keys separated by spaces are pressed in
  order.
- `Leader` is `config.leader`, which is `Ctrl+k` unless you set it.
- The Action column names the type to bind. [`install_default_keymap`](src/lib.rs) shows where each
  one that belongs to another plugin is imported from.
- **(LSP)** needs a language server for the file, and **(TS)** a Tree-sitter grammar.
- In normal and select mode, a number typed first is a count: `3 x` selects three lines.

- [Normal mode](#normal-mode)
  - [Movement](#movement)
  - [Changes](#changes)
  - [Selection manipulation](#selection-manipulation)
  - [Search](#search)
  - [Goto](#goto)
  - [Match](#match)
  - [View](#view)
  - [Leader](#leader)
  - [Next and previous](#next-and-previous)
- [Insert mode](#insert-mode)
- [Select mode](#select-mode)
- [Popups](#popups)
- [Commands](#commands)

## Normal mode

The editor starts in normal mode. `Esc` returns to it from insert and select mode. `:` opens the
[command palette](#commands).

### Movement

`f`, `F`, `t` and `T` are not confined to the current line.

| Key | Description | Action |
| --- | --- | --- |
| `h`, `Left` | Move left | `MoveCharLeft` |
| `j`, `Down` | Move down a visual line | `MoveDownVisualLine` |
| `k`, `Up` | Move up a visual line | `MoveUpVisualLine` |
| `l`, `Right` | Move right | `MoveCharRight` |
| `w` | Select to the start of the next word | `MoveToNextWordStart` |
| `b` | Select back to the start of the previous word | `MoveToPrevWordStart` |
| `e` | Select to the end of the next word | `MoveToNextWordEnd` |
| `W` | Select to the start of the next whitespace-delimited word | `MoveToNextLongWordStart` |
| `B` | Select back to the start of the previous whitespace-delimited word | `MoveToPrevLongWordStart` |
| `E` | Select to the end of the next whitespace-delimited word | `MoveToNextLongWordEnd` |
| `f` `<char>` | Move to the next `<char>` | `FindNextChar` |
| `F` `<char>` | Move to the previous `<char>` | `FindPrevChar` |
| `t` `<char>` | Move to just before the next `<char>` | `FindTillNextChar` |
| `T` `<char>` | Move to just after the previous `<char>` | `FindTillPrevChar` |
| `Alt+.` | Make the last motion again, `<count>` times | `RepeatLastMotion` |
| `Home` | Go to the start of the line | `GotoLineStart` |
| `End` | Go to the end of the line | `GotoLineEnd` |
| `G` | Go to line `<count>`, or to the last line without a count | `GotoLine` |
| `Ctrl+b`, `PageUp` | Move up a page | `MovePageUp` |
| `Ctrl+f`, `PageDown` | Move down a page | `MovePageDown` |
| `Ctrl+u` | Move up half a page | `MoveHalfPageUp` |
| `Ctrl+d` | Move down half a page | `MoveHalfPageDown` |
| `Ctrl+o` | Go back in the jump list | `JumpBackward` |
| `Ctrl+i`, `Tab` | Go forward in the jump list | `JumpForward` |
| `Ctrl+s` | Add the selection to the jump list | `AddJump` |

`Alt+.` repeats `f`, `F`, `t`, `T`, `m i`, `m a`, the paragraph and syntax tree motions under `]` and
`[`, and `Alt+` with `o`, `i`, `p`, `n`, `b` or `e`, each with the count it was given. As in Helix, it
does not repeat others such as `w`. Diagnostics (`] d`) and changes (`] g`) are other plugins' and
are not repeated either. It extends the selection in select mode and moves it in normal mode; Helix
repeats finds, `Alt+b` and `Alt+e` as they were first made.

### Changes

`.` repeats inserts alone, as in Helix: `c` and what was typed after it, and not `d` or `r`. What
is typed after an arrow key has left the inserted text is repeated on its own; Helix repeats the
arrow key too. Keys that changed nothing are not repeated.

`y`, `d`, `c`, `p`, `P` and `R` use Keydo's own yank register. The system clipboard is under
[`Leader`](#leader).

| Key | Description | Action |
| --- | --- | --- |
| `r` `<char>` | Replace each selected character with `<char>` | `ReplaceChar` |
| `R` | Replace the selection with yanked text | `ReplaceWithYankedText` |
| `~` | Switch the case of the selection | `SwitchCase` |
| `` ` `` | Convert the selection to lowercase | `SwitchToLowercase` |
| `` Alt+` `` | Convert the selection to uppercase | `SwitchToUppercase` |
| `i` | Insert before the selection | `InsertBeforeSelection` |
| `a` | Insert after the selection | `AppendAfterSelection` |
| `I` | Insert at the start of the line, after its indentation | `InsertAtLineStart` |
| `A` | Insert at the end of the line | `AppendAtLineEnd` |
| `o` | Open a line below the selection | `OpenLineBelow` |
| `O` | Open a line above the selection | `OpenLineAbove` |
| `.` | Make the last insert again, with the key that started it, `<count>` times | `RepeatLastInsert` |
| `u` | Undo | `Undo` |
| `U` | Redo | `Redo` |
| `y` | Yank the selection | `Yank` |
| `p` | Paste after the selection | `PasteAfter` |
| `P` | Paste before the selection | `PasteBefore` |
| `>` | Indent the selected lines | `IndentSelection` |
| `<` | Unindent the selected lines | `UnindentSelection` |
| `=` | Reindent the selected lines by the language's rules (**TS**) | `ReindentSelection` |
| `d` | Delete the selection, yanking it | `DeleteSelection` |
| `Alt+d` | Delete the selection without yanking it | `DeleteSelectionWithoutYanking` |
| `c` | Change the selection: delete it, yanking it, and insert | `ChangeSelection` |
| `Alt+c` | Change the selection without yanking it | `ChangeSelectionWithoutYanking` |
| `J` | Join the selected lines | `JoinLines` |
| `Alt+J` | Join the selected lines and select the spaces put between them | `JoinLinesAndSelectSpaces` |
| `Ctrl+a` | Add `<count>` to the selected number | `IncrementNumber` |
| `Ctrl+x` | Subtract `<count>` from the selected number | `DecrementNumber` |
| `Ctrl+c` | Comment or uncomment the selected lines | `ToggleComments` |

### Selection manipulation

| Key | Description | Action |
| --- | --- | --- |
| `v` | Enter [select mode](#select-mode) | `EnterSelectMode` |
| `x` | Select the current line, or extend to the next if it is selected | `ExpandLineSelection` |
| `X` | Extend the selection to whole lines | `ExtendToLineBounds` |
| `Alt+x` | Shrink the selection to the whole lines inside it | `ShrinkToLineBounds` |
| `%` | Select the whole file | `SelectAll` |
| `_` | Trim whitespace from the ends of the selection | `TrimSelections` |
| `;` | Collapse the selection to a cursor | `CollapseSelection` |
| `Alt+;` | Swap the cursor and anchor of the selection | `FlipSelections` |
| `Alt+:` | Make every selection face forward | `EnsureSelectionsForward` |
| `s` | Select every regex match inside the selection | `SelectRegexMatchesInSelection` |
| `S` | Split the selection on regex matches | `SplitSelectionOnRegex` |
| `Alt+s` | Split the selection into one per line | `SplitSelectionOnNewlines` |
| `K` | Keep the selections a regex matches | `KeepMatchingSelections` |
| `Alt+K` | Remove the selections a regex matches | `RemoveMatchingSelections` |
| `C` | Copy the selection onto the next line | `AddSelectionOnNextLine` |
| `Alt+C` | Copy the selection onto the previous line | `AddSelectionOnPrevLine` |
| `,` | Keep only the primary selection | `KeepPrimarySelection` |
| `Alt+,` | Remove the primary selection | `RemovePrimarySelection` |
| `(` | Make the previous selection primary | `RotateSelectionsBackward` |
| `)` | Make the next selection primary | `RotateSelectionsForward` |
| `Alt+-` | Merge all selections into one | `MergeSelections` |
| `Alt+_` | Merge selections that touch or overlap | `MergeConsecutiveSelections` |
| `Alt+o`, `Alt+Up` | Expand the selection to the parent syntax node (**TS**) | `ExpandSelection` |
| `Alt+i`, `Alt+Down` | Shrink the selection back down the syntax tree (**TS**) | `ShrinkSelection` |
| `Alt+p`, `Alt+Left` | Select the previous sibling syntax node (**TS**) | `SelectPrevSibling` |
| `Alt+n`, `Alt+Right` | Select the next sibling syntax node (**TS**) | `SelectNextSibling` |
| `Alt+b` | Move to the start of the parent syntax node (**TS**) | `MoveToParentNodeStart` |
| `Alt+e` | Move past the end of the parent syntax node (**TS**) | `MoveToParentNodeEnd` |

### Search

| Key | Description | Action |
| --- | --- | --- |
| `/` | Search for a regex | `OpenSearch` |
| `?` | Search backward for a regex | `OpenSearchBackward` |
| `n` | Select the next match | `GotoNextMatch` |
| `N` | Select the previous match | `GotoPrevMatch` |
| `*` | Search for the selection, as a whole word | `UseSelectionForSearch` |
| `Alt+*` | Search for the selection | `UseSelectionForSearchWithoutWordBoundaries` |

### Goto

Press `g`, then:

| Key | Description | Action |
| --- | --- | --- |
| `g` | Go to the start of the file, or to line `<count>` | `GotoFileStart` |
| `e` | Go to the last line | `GotoLastLine` |
| `\|` | Go to column `<count>` | `GotoColumn` |
| `h` | Go to the start of the line | `GotoLineStart` |
| `l` | Go to the end of the line | `GotoLineEnd` |
| `s` | Go to the first non-whitespace character of the line | `GotoFirstNonWhitespace` |
| `t` | Go to the top of the window | `GotoWindowTop` |
| `c` | Go to the middle of the window | `GotoWindowCenter` |
| `b` | Go to the bottom of the window | `GotoWindowBottom` |
| `j` | Move down a textual line, ignoring soft wrap | `MoveDownLine` |
| `k` | Move up a textual line, ignoring soft wrap | `MoveUpLine` |
| `w` | Label the words on screen and select the one whose label is typed | `JumpToWord` |
| `.` | Go to the last edit in this buffer | `GotoLastEdit` |
| `d` | Go to the definition (**LSP**) | `GotoDefinition` |
| `D` | Go to the declaration (**LSP**) | `GotoDeclaration` |
| `y` | Go to the type definition (**LSP**) | `GotoTypeDefinition` |
| `i` | Go to the implementation (**LSP**) | `GotoImplementation` |
| `r` | List the references (**LSP**) | `FindReferences` |
| `f` | Open the file named under the cursor or by the selection | `GotoFile` |
| `a` | Go to the last accessed other buffer | `GotoLastAccessedBuffer` |
| `m` | Go to the last edited other buffer | `GotoLastEditedBuffer` |
| `n` | Go to the next buffer | `GotoNextBuffer` |
| `p` | Go to the previous buffer | `GotoPrevBuffer` |

### Match

Press `m`, then:

| Key | Description | Action |
| --- | --- | --- |
| `m` | Go to the matching bracket | `GotoMatchingBracket` |
| `s` `<char>` | Surround the selection with `<char>`, or with line breaks for `Enter` | `SurroundSelection` |
| `r` `<from>` `<to>` | Replace the surrounding `<from>` with `<to>` | `ReplaceSurroundingPair` |
| `d` `<char>` | Delete the surrounding `<char>` | `DeleteSurroundingPair` |
| `i` `<object>` | Select inside a text object | `SelectInsideTextObject` |
| `a` `<object>` | Select around a text object | `SelectAroundTextObject` |

Either side of a bracket stands for the pair. When replacing or deleting, `m` names the closest pair
and a count picks one further out.

These keys name an `<object>`:

| Key | Text object |
| --- | --- |
| `w` | Word |
| `W` | Whitespace-delimited word |
| `p` | Paragraph |
| `f` | Function (**TS**) |
| `t` | Type (**TS**) |
| `a` | Parameter or argument (**TS**) |
| `c` | Comment (**TS**) |
| `T` | Test (**TS**) |
| `e` | Entry of a collection (**TS**) |
| `x` | XML, HTML or JSX element (**TS**) |
| `m` | Closest pair of delimiters |
| `(`, `[`, `{`, `<`, `"`, `'` and other punctuation | That pair of delimiters |

### View

Press `z`, then:

| Key | Description | Action |
| --- | --- | --- |
| `z`, `c` | Center the cursor's line vertically | `AlignViewCenter` |
| `t` | Put the cursor's line at the top of the window | `AlignViewTop` |
| `b` | Put the cursor's line at the bottom of the window | `AlignViewBottom` |
| `m` | Center the cursor's column horizontally | `CenterCursorColumn` |
| `j`, `Down` | Scroll down a line | `ScrollDown` |
| `k`, `Up` | Scroll up a line | `ScrollUp` |
| `Ctrl+f`, `PageDown` | Move down a page | `MovePageDown` |
| `Ctrl+b`, `PageUp` | Move up a page | `MovePageUp` |
| `Ctrl+d` | Move down half a page | `MoveHalfPageDown` |
| `Ctrl+u` | Move up half a page | `MoveHalfPageUp` |

### Leader

Press `Leader`, then:

| Key | Description | Action |
| --- | --- | --- |
| `j` | Open the jump list | `OpenJumpList` |
| `k` | Show documentation for the symbol under the cursor (**LSP**) | `Hover` |
| `s` | List the symbols in this file (**LSP**) | `OpenDocumentSymbols` |
| `S` | Search the project's symbols (**LSP**) | `OpenWorkspaceSymbols` |
| `r` | Rename the symbol under the cursor (**LSP**) | `RenameSymbol` |
| `a` | List code actions (**LSP**) | `OpenCodeActions` |
| `c` | Comment or uncomment the selected lines | `ToggleComments` |
| `C` | Add or remove a block comment around the selection | `ToggleBlockComments` |
| `Alt+c` | Comment or uncomment the selected lines with line comments | `ToggleLineComments` |
| `y` | Yank the selection to the system clipboard | `YankToSystemClipboard` |
| `p` | Paste the system clipboard after the selection | `PasteSystemClipboardAfter` |
| `P` | Paste the system clipboard before the selection | `PasteSystemClipboardBefore` |
| `R` | Replace the selection with the system clipboard | `ReplaceWithSystemClipboard` |

### Next and previous

| Key | Description | Action |
| --- | --- | --- |
| `] d` | Go to the next diagnostic (**LSP**) | `GotoNextDiagnostic` |
| `[ d` | Go to the previous diagnostic (**LSP**) | `GotoPrevDiagnostic` |
| `] D` | Go to the last diagnostic in the file (**LSP**) | `GotoLastDiagnostic` |
| `[ D` | Go to the first diagnostic in the file (**LSP**) | `GotoFirstDiagnostic` |
| `] f` | Select the next function (**TS**) | `GotoNextFunction` |
| `[ f` | Select the previous function (**TS**) | `GotoPrevFunction` |
| `] t` | Select the next type definition (**TS**) | `GotoNextType` |
| `[ t` | Select the previous type definition (**TS**) | `GotoPrevType` |
| `] a` | Select the next parameter or argument (**TS**) | `GotoNextParameter` |
| `[ a` | Select the previous parameter or argument (**TS**) | `GotoPrevParameter` |
| `] c` | Select the next comment (**TS**) | `GotoNextComment` |
| `[ c` | Select the previous comment (**TS**) | `GotoPrevComment` |
| `] T` | Select the next test (**TS**) | `GotoNextTest` |
| `[ T` | Select the previous test (**TS**) | `GotoPrevTest` |
| `] e` | Select the next entry of a collection (**TS**) | `GotoNextEntry` |
| `[ e` | Select the previous entry of a collection (**TS**) | `GotoPrevEntry` |
| `] x` | Select the next XML, HTML or JSX element (**TS**) | `GotoNextElement` |
| `[ x` | Select the previous XML, HTML or JSX element (**TS**) | `GotoPrevElement` |
| `] p` | Select to the start of the next paragraph | `MoveToNextParagraph` |
| `[ p` | Select back to the start of the previous paragraph | `MoveToPrevParagraph` |
| `] Space` | Add a blank line below | `InsertNewlineBelow` |
| `[ Space` | Add a blank line above | `InsertNewlineAbove` |

## Insert mode

Keys that are not bound type text.

| Key | Description | Action |
| --- | --- | --- |
| `Esc` | Return to normal mode | `ExitInsertMode` |
| `Tab` | After text on the line, move past the end of the syntax node; otherwise insert a tab | `SmartTab` |
| `Shift+Tab` | Insert a tab | `InsertTab` |
| `Left` | Move left | `MoveCharLeft` |
| `Right` | Move right | `MoveCharRight` |
| `Up` | Move up a textual line | `MoveUpLine` |
| `Down` | Move down a textual line | `MoveDownLine` |
| `Home` | Go to the start of the line | `GotoLineStart` |
| `End` | Go past the last character of the line | `GotoLineBreak` |
| `PageUp` | Move up a page | `MovePageUp` |
| `PageDown` | Move down a page | `MovePageDown` |

## Select mode

Press `v` in normal mode to enter select mode, where movements extend the selection. The keys in the
table run different actions than in normal mode. Every other normal mode key does the same in both,
except `Leader j`, `Leader k`, `Leader r`, `Leader s` and `Leader S`, which select mode does not bind.

| Key | Description | Action |
| --- | --- | --- |
| `v`, `Esc` | Return to normal mode, keeping the selection | `ExitSelectMode` |
| `h`, `Left` | Extend left | `ExtendCharLeft` |
| `j`, `Down` | Extend down a visual line | `ExtendDownVisualLine` |
| `k`, `Up` | Extend up a visual line | `ExtendUpVisualLine` |
| `l`, `Right` | Extend right | `ExtendCharRight` |
| `w` | Extend to the start of the next word | `ExtendToNextWordStart` |
| `b` | Extend back to the start of the previous word | `ExtendToPrevWordStart` |
| `e` | Extend to the end of the next word | `ExtendToNextWordEnd` |
| `W` | Extend to the start of the next whitespace-delimited word | `ExtendToNextLongWordStart` |
| `B` | Extend back to the start of the previous whitespace-delimited word | `ExtendToPrevLongWordStart` |
| `E` | Extend to the end of the next whitespace-delimited word | `ExtendToNextLongWordEnd` |
| `f` `<char>` | Extend to the next `<char>` | `ExtendToNextChar` |
| `F` `<char>` | Extend to the previous `<char>` | `ExtendToPrevChar` |
| `t` `<char>` | Extend to just before the next `<char>` | `ExtendTillNextChar` |
| `T` `<char>` | Extend to just after the previous `<char>` | `ExtendTillPrevChar` |
| `Home`, `g h` | Extend to the start of the line | `ExtendToLineStart` |
| `End`, `g l` | Extend to the end of the line | `ExtendToLineEnd` |
| `G` | Extend to line `<count>`, or to the last line without a count | `ExtendToLine` |
| `Ctrl+b`, `PageUp`, `z Ctrl+b`, `z PageUp` | Extend up a page | `ExtendPageUp` |
| `Ctrl+f`, `PageDown`, `z Ctrl+f`, `z PageDown` | Extend down a page | `ExtendPageDown` |
| `Ctrl+u`, `z Ctrl+u` | Extend up half a page | `ExtendHalfPageUp` |
| `Ctrl+d`, `z Ctrl+d` | Extend down half a page | `ExtendHalfPageDown` |
| `Alt+b` | Extend to the start of the parent syntax node (**TS**) | `ExtendToParentNodeStart` |
| `Alt+e` | Extend past the end of the parent syntax node (**TS**) | `ExtendToParentNodeEnd` |
| `g g` | Extend to the start of the file, or to line `<count>` | `ExtendToFileStart` |
| `g e` | Extend to the last line | `ExtendToLastLine` |
| `g \|` | Extend to column `<count>` | `ExtendToColumn` |
| `g s` | Extend to the first non-whitespace character of the line | `ExtendToFirstNonWhitespace` |
| `g t` | Extend to the top of the window | `ExtendToWindowTop` |
| `g c` | Extend to the middle of the window | `ExtendToWindowCenter` |
| `g b` | Extend to the bottom of the window | `ExtendToWindowBottom` |
| `g j` | Extend down a textual line, ignoring soft wrap | `ExtendDownLine` |
| `g k` | Extend up a textual line, ignoring soft wrap | `ExtendUpLine` |
| `n` | Add the next match to the selection | `AddCursorAtNextMatch` |
| `N` | Add the previous match to the selection | `AddCursorAtPrevMatch` |
| `g w` | Label the words on screen and extend to the one whose label is typed | `ExtendToWord` |
| `g .` | Extend to the last edit in this buffer | `ExtendToLastEdit` |
| `m m` | Extend to the matching bracket | `ExtendToMatchingBracket` |
| `z j`, `z Down` | Scroll down a line, extending if the cursor is pulled along | `ExtendScrollDown` |
| `z k`, `z Up` | Scroll up a line, extending if the cursor is pulled along | `ExtendScrollUp` |
| `] f` | Extend to the next function (**TS**) | `ExtendToNextFunction` |
| `[ f` | Extend to the previous function (**TS**) | `ExtendToPrevFunction` |
| `] t` | Extend to the next type definition (**TS**) | `ExtendToNextType` |
| `[ t` | Extend to the previous type definition (**TS**) | `ExtendToPrevType` |
| `] a` | Extend to the next parameter or argument (**TS**) | `ExtendToNextParameter` |
| `[ a` | Extend to the previous parameter or argument (**TS**) | `ExtendToPrevParameter` |
| `] c` | Extend to the next comment (**TS**) | `ExtendToNextComment` |
| `[ c` | Extend to the previous comment (**TS**) | `ExtendToPrevComment` |
| `] T` | Extend to the next test (**TS**) | `ExtendToNextTest` |
| `[ T` | Extend to the previous test (**TS**) | `ExtendToPrevTest` |
| `] e` | Extend to the next entry of a collection (**TS**) | `ExtendToNextEntry` |
| `[ e` | Extend to the previous entry of a collection (**TS**) | `ExtendToPrevEntry` |
| `] x` | Extend to the next XML, HTML or JSX element (**TS**) | `ExtendToNextElement` |
| `[ x` | Extend to the previous XML, HTML or JSX element (**TS**) | `ExtendToPrevElement` |
| `] p` | Extend to the start of the next paragraph | `ExtendToNextParagraph` |
| `[ p` | Extend back to the start of the previous paragraph | `ExtendToPrevParagraph` |

## Popups

These keys come before the mode's while the popup is open.

### Completion list

`Esc` leaves insert mode, which closes the list.

| Key | Description | Action |
| --- | --- | --- |
| `Enter` | Insert the selected completion | `AcceptCompletion` |
| `Tab`, `Down`, `Ctrl+n` | Select the next completion | `NextCompletion` |
| `Shift+Tab`, `Up`, `Ctrl+p` | Select the previous completion | `PrevCompletion` |
| `Ctrl+e` | Close the list | `CancelCompletion` |

### Hover panel

| Key | Description | Action |
| --- | --- | --- |
| `Ctrl+d` | Scroll down half the panel's height | `ScrollHoverDown` |
| `Ctrl+u` | Scroll up half the panel's height | `ScrollHoverUp` |

### Snippet

These apply while a snippet has tabstops to fill. An open completion list takes `Tab` first.

| Key | Description | Action |
| --- | --- | --- |
| `Tab` | Select the next tabstop | `GotoNextTabstop` |
| `Shift+Tab` | Select the previous tabstop | `GotoPrevTabstop` |

## Commands

`:` runs `OpenCommandPalette`, which searches every action. These names run one directly:

| Name | Description | Action |
| --- | --- | --- |
| `w`, `w!` | Save | `SaveBuffer` |
| `wa` | Save every file with unsaved changes | `SaveAllBuffers` |
| `wq`, `wq!`, `x` | Save, then close the window | `SaveAndCloseWindow` |
| `q`, `q!` | Close the window, without saving | `CloseWindow` |

Anything else, such as `:o`, `:qa` or `:wqa`, is an ordinary search of the palette, so look at what
it found before pressing `Enter`. Unlike in Helix, `:q` does not stop for unsaved changes, and
closing the last window loses them. You can
[add names](../../docs/guides/configuration.md#command-aliases) of your own.
