# keydo_helix_movement

Helix-style modes and key bindings for Keydo.

Set `HelixMovementFactory` as the movement in `GlobalConfig` and add `HelixMovementPlugin` with the
plugins it requires. [Configuration](../../docs/guides/configuration.md#movement) covers this, and
how to bind your own keys or remove these.

The tables follow the layout of [Helix's keymap](https://docs.helix-editor.com/keymap.html).

- Keys in one cell separated by commas are alternatives. Keys separated by spaces are pressed in
  order.
- `Leader` is `config.leader`: `Space` in the starter, `Ctrl+k` if you do not set one.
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

## Normal mode

The editor starts in normal mode. `Esc` returns to it from insert and select mode.

### Movement

`f`, `F`, `t` and `T` are not confined to the current line.

| Key | Description | Action |
| --- | --- | --- |
| `h`, `Left` | Move left | `MoveCharLeft` |
| `j`, `Down` | Move down a visual line | `MoveVisualLineDown` |
| `k`, `Up` | Move up a visual line | `MoveVisualLineUp` |
| `l`, `Right` | Move right | `MoveCharRight` |
| `w` | Select to the start of the next word | `MoveNextWordStart` |
| `b` | Select back to the start of the previous word | `MovePrevWordStart` |
| `e` | Select to the end of the next word | `MoveNextWordEnd` |
| `W` | Select to the start of the next whitespace-delimited word | `MoveNextLongWordStart` |
| `B` | Select back to the start of the previous whitespace-delimited word | `MovePrevLongWordStart` |
| `E` | Select to the end of the next whitespace-delimited word | `MoveNextLongWordEnd` |
| `f` `<char>` | Move to the next `<char>` | `FindNextChar` |
| `F` `<char>` | Move to the previous `<char>` | `FindPrevChar` |
| `t` `<char>` | Move to just before the next `<char>` | `FindTillChar` |
| `T` `<char>` | Move to just after the previous `<char>` | `TillPrevChar` |
| `Home` | Go to the start of the line | `GotoLineStart` |
| `End` | Go to the end of the line | `GotoLineEnd` |
| `G` | Go to line `<count>`, or to the last line without a count | `GotoLine` |
| `Ctrl+b`, `PageUp` | Move up a page | `MovePageUp` |
| `Ctrl+f`, `PageDown` | Move down a page | `MovePageDown` |
| `Ctrl+u` | Move up half a page | `MoveHalfPageUp` |
| `Ctrl+d` | Move down half a page | `MoveHalfPageDown` |
| `Ctrl+o` | Go back in the jump list | `JumpBackward` |
| `Ctrl+i`, `Tab` | Go forward in the jump list | `JumpForward` |
| `Ctrl+s` | Save the selection to the jump list | `SaveSelection` |

### Changes

`y`, `d`, `c`, `p`, `P` and `R` use Keydo's own yank register. The system clipboard is under
[`Leader`](#leader).

| Key | Description | Action |
| --- | --- | --- |
| `r` `<char>` | Replace each selected character with `<char>` | `ReplaceChar` |
| `R` | Replace the selection with yanked text | `ReplaceWithYanked` |
| `~` | Switch the case of the selection | `SwitchCase` |
| `` ` `` | Convert the selection to lowercase | `SwitchToLowercase` |
| `` Alt+` `` | Convert the selection to uppercase | `SwitchToUppercase` |
| `i` | Insert before the selection | `InsertBefore` |
| `a` | Insert after the selection | `AppendAfter` |
| `I` | Insert at the start of the line, after its indentation | `InsertAtLineStart` |
| `A` | Insert at the end of the line | `AppendAtLineEnd` |
| `o` | Open a line below the selection | `OpenBelow` |
| `O` | Open a line above the selection | `OpenAbove` |
| `u` | Undo | `Undo` |
| `U` | Redo | `Redo` |
| `y` | Yank the selection | `Yank` |
| `p` | Paste after the selection | `PasteAfter` |
| `P` | Paste before the selection | `PasteBefore` |
| `>` | Indent the selected lines | `IndentSelection` |
| `<` | Unindent the selected lines | `UnindentSelection` |
| `=` | Reindent the selected lines by the language's rules (**TS**) | `ReindentSelection` |
| `d` | Delete the selection, yanking it | `DeleteSelection` |
| `Alt+d` | Delete the selection without yanking it | `DeleteSelectionNoYank` |
| `c` | Change the selection: delete it, yanking it, and insert | `ChangeSelection` |
| `Alt+c` | Change the selection without yanking it | `ChangeSelectionNoYank` |
| `J` | Join the selected lines | `JoinSelections` |
| `Alt+J` | Join the selected lines and select the spaces put between them | `JoinSelectionsSpace` |
| `Ctrl+a` | Add `<count>` to the selected number | `IncrementNumber` |
| `Ctrl+x` | Subtract `<count>` from the selected number | `DecrementNumber` |
| `Ctrl+c` | Comment or uncomment the selected lines | `ToggleComments` |

### Selection manipulation

| Key | Description | Action |
| --- | --- | --- |
| `v` | Enter [select mode](#select-mode) | `EnterSelectMode` |
| `x` | Select the current line, or extend to the next if it is selected | `ExtendLineBelow` |
| `X` | Extend the selection to whole lines | `ExtendToLineBounds` |
| `Alt+x` | Shrink the selection to the whole lines inside it | `ShrinkToLineBounds` |
| `%` | Select the whole file | `SelectAll` |
| `_` | Trim whitespace from the ends of the selection | `TrimSelections` |
| `;` | Collapse the selection to a cursor | `CollapseSelection` |
| `Alt+;` | Swap the cursor and anchor of the selection | `FlipSelections` |
| `Alt+:` | Make every selection face forward | `EnsureSelectionsForward` |
| `s` | Select every regex match inside the selection | `SelectRegex` |
| `S` | Split the selection on regex matches | `SplitSelection` |
| `Alt+s` | Split the selection into one per line | `SplitSelectionOnNewline` |
| `K` | Keep the selections a regex matches | `KeepSelections` |
| `Alt+K` | Remove the selections a regex matches | `RemoveSelections` |
| `C` | Copy the selection onto the next line | `CopySelectionOnNextLine` |
| `Alt+C` | Copy the selection onto the previous line | `CopySelectionOnPrevLine` |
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
| `Alt+b` | Move to the start of the parent syntax node (**TS**) | `MoveParentNodeStart` |
| `Alt+e` | Move past the end of the parent syntax node (**TS**) | `MoveParentNodeEnd` |

### Search

| Key | Description | Action |
| --- | --- | --- |
| `/` | Search for a regex | `OpenSearch` |
| `?` | Search backward for a regex | `OpenSearchBackward` |
| `n` | Select the next match | `SearchNext` |
| `N` | Select the previous match | `SearchPrev` |
| `*` | Search for the selection, as a whole word | `SearchSelection` |
| `Alt+*` | Search for the selection | `SearchSelectionPlain` |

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
| `j` | Move down a textual line, ignoring soft wrap | `MoveLineDown` |
| `k` | Move up a textual line, ignoring soft wrap | `MoveLineUp` |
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
| `s` `<char>` | Surround the selection with `<char>`, or with line breaks for `Enter` | `SurroundAdd` |
| `r` `<from>` `<to>` | Replace the surrounding `<from>` with `<to>` | `SurroundReplace` |
| `d` `<char>` | Delete the surrounding `<char>` | `SurroundDelete` |
| `i` `<object>` | Select inside a text object | `SelectTextObjectInside` |
| `a` `<object>` | Select around a text object | `SelectTextObjectAround` |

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
| `m` | Center the cursor's column horizontally | `AlignViewMiddle` |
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
| `s` | List the symbols in this file (**LSP**) | `DocumentSymbols` |
| `S` | Search the project's symbols (**LSP**) | `WorkspaceSymbols` |
| `r` | Rename the symbol under the cursor (**LSP**) | `Rename` |
| `a` | List code actions (**LSP**) | `CodeActions` |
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
| `] d` | Go to the next diagnostic (**LSP**) | `NextDiagnostic` |
| `[ d` | Go to the previous diagnostic (**LSP**) | `PrevDiagnostic` |
| `] D` | Go to the last diagnostic in the file (**LSP**) | `LastDiagnostic` |
| `[ D` | Go to the first diagnostic in the file (**LSP**) | `FirstDiagnostic` |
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
| `] p` | Select to the start of the next paragraph | `MoveNextParagraph` |
| `[ p` | Select back to the start of the previous paragraph | `MovePrevParagraph` |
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
| `Up` | Move up a textual line | `MoveLineUp` |
| `Down` | Move down a textual line | `MoveLineDown` |
| `Home` | Go to the start of the line | `GotoLineStart` |
| `End` | Go past the last character of the line | `GotoLineEndNewline` |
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
| `j`, `Down` | Extend down a visual line | `ExtendVisualLineDown` |
| `k`, `Up` | Extend up a visual line | `ExtendVisualLineUp` |
| `l`, `Right` | Extend right | `ExtendCharRight` |
| `w` | Extend to the start of the next word | `ExtendNextWordStart` |
| `b` | Extend back to the start of the previous word | `ExtendPrevWordStart` |
| `e` | Extend to the end of the next word | `ExtendNextWordEnd` |
| `W` | Extend to the start of the next whitespace-delimited word | `ExtendNextLongWordStart` |
| `B` | Extend back to the start of the previous whitespace-delimited word | `ExtendPrevLongWordStart` |
| `E` | Extend to the end of the next whitespace-delimited word | `ExtendNextLongWordEnd` |
| `f` `<char>` | Extend to the next `<char>` | `ExtendFindNextChar` |
| `F` `<char>` | Extend to the previous `<char>` | `ExtendFindPrevChar` |
| `t` `<char>` | Extend to just before the next `<char>` | `ExtendFindTillChar` |
| `T` `<char>` | Extend to just after the previous `<char>` | `ExtendTillPrevChar` |
| `Home`, `g h` | Extend to the start of the line | `ExtendLineStart` |
| `End`, `g l` | Extend to the end of the line | `ExtendLineEnd` |
| `G` | Extend to line `<count>`, or to the last line without a count | `ExtendLine` |
| `Ctrl+b`, `PageUp`, `z Ctrl+b`, `z PageUp` | Extend up a page | `ExtendPageUp` |
| `Ctrl+f`, `PageDown`, `z Ctrl+f`, `z PageDown` | Extend down a page | `ExtendPageDown` |
| `Ctrl+u`, `z Ctrl+u` | Extend up half a page | `ExtendHalfPageUp` |
| `Ctrl+d`, `z Ctrl+d` | Extend down half a page | `ExtendHalfPageDown` |
| `Alt+b` | Extend to the start of the parent syntax node (**TS**) | `ExtendParentNodeStart` |
| `Alt+e` | Extend past the end of the parent syntax node (**TS**) | `ExtendParentNodeEnd` |
| `g g` | Extend to the start of the file, or to line `<count>` | `ExtendFileStart` |
| `g e` | Extend to the last line | `ExtendLastLine` |
| `g \|` | Extend to column `<count>` | `ExtendColumn` |
| `g s` | Extend to the first non-whitespace character of the line | `ExtendFirstNonWhitespace` |
| `g t` | Extend to the top of the window | `ExtendWindowTop` |
| `g c` | Extend to the middle of the window | `ExtendWindowCenter` |
| `g b` | Extend to the bottom of the window | `ExtendWindowBottom` |
| `g j` | Extend down a textual line, ignoring soft wrap | `ExtendLineDown` |
| `g k` | Extend up a textual line, ignoring soft wrap | `ExtendLineUp` |
| `n` | Add the next match to the selection | `ExtendSearchNext` |
| `N` | Add the previous match to the selection | `ExtendSearchPrev` |
| `g w` | Label the words on screen and extend to the one whose label is typed | `ExtendToWord` |
| `g .` | Extend to the last edit in this buffer | `ExtendLastEdit` |
| `m m` | Extend to the matching bracket | `ExtendMatchingBracket` |
| `z j`, `z Down` | Scroll down a line, extending if the cursor is pulled along | `ExtendScrollDown` |
| `z k`, `z Up` | Scroll up a line, extending if the cursor is pulled along | `ExtendScrollUp` |
| `] f` | Extend to the next function (**TS**) | `ExtendNextFunction` |
| `[ f` | Extend to the previous function (**TS**) | `ExtendPrevFunction` |
| `] t` | Extend to the next type definition (**TS**) | `ExtendNextType` |
| `[ t` | Extend to the previous type definition (**TS**) | `ExtendPrevType` |
| `] a` | Extend to the next parameter or argument (**TS**) | `ExtendNextParameter` |
| `[ a` | Extend to the previous parameter or argument (**TS**) | `ExtendPrevParameter` |
| `] c` | Extend to the next comment (**TS**) | `ExtendNextComment` |
| `[ c` | Extend to the previous comment (**TS**) | `ExtendPrevComment` |
| `] T` | Extend to the next test (**TS**) | `ExtendNextTest` |
| `[ T` | Extend to the previous test (**TS**) | `ExtendPrevTest` |
| `] e` | Extend to the next entry of a collection (**TS**) | `ExtendNextEntry` |
| `[ e` | Extend to the previous entry of a collection (**TS**) | `ExtendPrevEntry` |
| `] x` | Extend to the next XML, HTML or JSX element (**TS**) | `ExtendNextElement` |
| `[ x` | Extend to the previous XML, HTML or JSX element (**TS**) | `ExtendPrevElement` |
| `] p` | Extend to the start of the next paragraph | `ExtendNextParagraph` |
| `[ p` | Extend back to the start of the previous paragraph | `ExtendPrevParagraph` |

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
| `Tab` | Select the next tabstop | `NextTabstop` |
| `Shift+Tab` | Select the previous tabstop | `PrevTabstop` |
