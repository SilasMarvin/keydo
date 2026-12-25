# keydo_vim_movement

Vim-style modes and key bindings for Keydo, with Neovim as the reference.

Set `VimMovementFactory` as the movement in `GlobalConfig` and add `VimMovementPlugin` with the
plugins it requires. [Configuration](../../docs/guides/configuration.md#movement) covers this, and
how to bind your own keys or remove these.

- Keys in one cell separated by commas are alternatives. Keys separated by spaces are pressed in
  order.
- The Action column names the type to bind. [`install_default_keymap`](src/lib.rs) shows where each
  one that belongs to another plugin is imported from.
- **(LSP)** needs a language server for the file, and **(TS)** a Tree-sitter grammar.
- A number typed first is a count. Counts multiply: `2 d 3 w` deletes six words.
- Every command works at all cursors. A register keeps what each cursor yanked, and pasting with as
  many cursors gives each its own.

Contents:

- [Several cursors](#several-cursors)
- [Motions](#motions)
- [Operators](#operators)
- [Text objects](#text-objects)
- [Normal mode](#normal-mode)
- [Visual modes](#visual-modes)
- [View](#view)
- [Insert mode](#insert-mode)
- [Popups](#popups)
- [Commands](#commands)
- [Registers](#registers)
- [Differences from Neovim](#differences-from-neovim)
- [Testing against Neovim](#testing-against-neovim)

## Several cursors

`Ctrl+v` with `I`, `A` or `c` types on every line of a block, and then leaves one cursor. Actions of
other plugins can leave several, such as `SelectRegex` of `keydo_buffer_search`, which has no key
here. Commands then work at each. `Esc` in normal mode, with no command typed, keeps only the primary.

## Motions

In normal mode a motion moves the cursor. In the visual modes it extends the selection, and after
an [operator](#operators) it says what to operate on.

| Key | Description | Action |
| --- | --- | --- |
| `h`, `Left`, `Backspace` | Left | `Left` |
| `l`, `Right`, `Space` | Right | `Right` |
| `j`, `Down`, `Ctrl+n` | Down a line, keeping the column | `LineDown` |
| `k`, `Up`, `Ctrl+p` | Up a line, keeping the column | `LineUp` |
| `g j` | Down a row as soft wrap draws them | `RowDown` |
| `g k` | Up a row as soft wrap draws them | `RowUp` |
| `w` | To the start of the next word | `NextWordStart` |
| `b` | Back to the start of a word | `PrevWordStart` |
| `e` | To the end of a word | `NextWordEnd` |
| `g e` | Back to the end of the previous word | `PrevWordEnd` |
| `W` | To the start of the next whitespace-delimited word | `NextLongWordStart` |
| `B` | Back to the start of a whitespace-delimited word | `PrevLongWordStart` |
| `E` | To the end of a whitespace-delimited word | `NextLongWordEnd` |
| `g E` | Back to the end of the previous whitespace-delimited word | `PrevLongWordEnd` |
| `0`, `Home` | To the first column of the line | `LineStart` |
| `^` | To the first character of the line that is not whitespace | `FirstNonBlank` |
| `$`, `End` | To the end of the line | `LineEnd` |
| `g _` | To the last character of the line that is not whitespace | `LastNonBlank` |
| `\|` | To column `<count>` | `Column` |
| `+`, `Enter` | To the first word of the next line | `NextLineFirstNonBlank` |
| `-` | To the first word of the previous line | `PrevLineFirstNonBlank` |
| `_` | To the first word of the line `<count>` - 1 below | `CurrentLine` |
| `g g` | To the first line, or to line `<count>` | `FirstLine` |
| `G` | To the last line, or to line `<count>` | `LastLine` |
| `%` | To the matching bracket, or `<count>` percent through the file | `MatchingBracket` |
| `}` | To the blank line after the paragraph | `NextParagraph` |
| `{` | To the blank line before the paragraph | `PrevParagraph` |
| `f` `<char>` | To the next `<char>` on the line | `FindChar` |
| `F` `<char>` | To the previous `<char>` on the line | `FindCharBack` |
| `t` `<char>` | To just before the next `<char>` on the line | `TillChar` |
| `T` `<char>` | To just after the previous `<char>` on the line | `TillCharBack` |
| `;` | Repeat the last `f`, `F`, `t` or `T` | `RepeatFind` |
| `,` | Repeat it the other way | `RepeatFindReversed` |
| `/` | To the next match of a pattern | `Search` |
| `?` | To the previous match of a pattern | `SearchBack` |
| `n` | To the next match, the way the last search went | `NextMatch` |
| `N` | To the next match, against the way the last search went | `PrevMatch` |
| `*` | To the next place the word under the cursor is | `SearchWord` |
| `#` | To the previous place the word under the cursor is | `SearchWordBack` |
| `g *` | As `*`, inside other words too | `SearchPartialWord` |
| `g #` | As `#`, inside other words too | `SearchPartialWordBack` |

Searches go around the ends of the file. A pattern is a Rust regular expression, which ignores case
unless it has an uppercase letter. In the visual modes `*` and `#` search for the selected text and
go back to normal mode.

## Operators

Follow one with a motion or a text object, or double it for whole lines: `d w`, `c i (`, `> >`. In
the visual modes it applies to the selection at once. `Esc` or `Ctrl+c` drops an operator still
waiting (`CancelCommand`).

| Key | Description | Action |
| --- | --- | --- |
| `d` | Delete | `Delete` |
| `c` | Delete and insert | `Change` |
| `y` | Yank | `Yank` |
| `>` | Indent lines | `Indent` |
| `<` | Unindent lines | `Unindent` |
| `=` | Reindent lines by the language's rules (**TS**) | `Reindent` |
| `g u` | Make lowercase; `g u u` for lines | `Lowercase` |
| `g U` | Make uppercase; `g U U` for lines | `Uppercase` |
| `g ~` | Switch case; `g ~ ~` for lines | `ToggleCase` |
| `g c` | Comment or uncomment lines; `g c c` for the current one | `Comment` |

## Text objects

After an operator or in the visual modes, `i` takes the inside of an object (`InsideObject`) and
`a` the object with what surrounds it (`AroundObject`).

| Key | Object |
| --- | --- |
| `w` | Word |
| `W` | Whitespace-delimited word |
| `p` | Paragraph |
| `(`, `)`, `b` | Parentheses |
| `[`, `]` | Square brackets |
| `{`, `}`, `B` | Curly braces |
| `<`, `>` | Angle brackets |
| `"`, `'`, `` ` `` | Quoted string on one line |

## Normal mode

The editor starts in normal mode. `Esc` drops a count or register typed so far, or
every cursor but the primary when there is none (`CancelCommand`).

| Key | Description | Action |
| --- | --- | --- |
| `i` | Insert before the cursor | `InsertBefore` |
| `a` | Insert after the cursor | `InsertAfter` |
| `I` | Insert before the first word of the line | `InsertAtFirstNonBlank` |
| `A` | Insert at the end of the line | `InsertAtLineEnd` |
| `o` | Insert on a new line below | `OpenLineBelow` |
| `O` | Insert on a new line above | `OpenLineAbove` |
| `v` | Select characters | `EnterVisual` |
| `V` | Select lines | `EnterVisualLine` |
| `Ctrl+v` | Select a block | `EnterVisualBlock` |
| `g v` | Select what was last selected | `Reselect` |
| `x`, `Delete` | Delete the character under the cursor | `DeleteChar` |
| `X` | Delete the character before the cursor | `DeleteCharBack` |
| `D` | Delete to the end of the line | `DeleteToLineEnd` |
| `C` | Delete to the end of the line and insert | `ChangeToLineEnd` |
| `s` | Delete the character under the cursor and insert | `SubstituteChar` |
| `S` | Empty the line and insert | `SubstituteLine` |
| `Y` | Yank to the end of the line | `YankToLineEnd` |
| `p` | Paste after the cursor, or below its line | `PasteAfter` |
| `P` | Paste before the cursor, or above its line | `PasteBefore` |
| `"` `<char>` | Use register `<char>` for the next yank, delete or paste | `NameRegister` |
| `r` `<char>` | Replace the character under the cursor with `<char>` | `ReplaceChar` |
| `~` | Switch the case of the character under the cursor and go right | `ToggleCharCase` |
| `J` | Join lines with a space between | `JoinLines` |
| `g J` | Join lines, changing no whitespace | `JoinLinesAsIs` |
| `Ctrl+a` | Add `<count>` to the number at or after the cursor | `AddToNumber` |
| `Ctrl+x` | Subtract `<count>` from the number at or after the cursor | `SubtractFromNumber` |
| `.` | Repeat the last change | `RepeatChange` |
| `u` | Undo a command, with all it typed | `UndoChange` |
| `Ctrl+r` | Redo | `RedoChange` |
| `:` | Open the [command palette](#commands) | `OpenCommandPalette` |
| `Z Z` | Save, then close the window | `SaveAndClose` |
| `Ctrl+o` | Go back in the jump list | `JumpBackward` |
| `Ctrl+i`, `Tab` | Go forward in the jump list | `JumpForward` |
| `K` | Show documentation (**LSP**) | `Hover` |
| `g d` | Go to the definition (**LSP**) | `GotoDefinition` |
| `g D` | Go to the declaration (**LSP**) | `GotoDeclaration` |
| `g f` | Go to the file under the cursor | `GotoFile` |
| `g O` | List the symbols in the file (**LSP**) | `DocumentSymbols` |
| `g r n` | Rename the symbol (**LSP**) | `Rename` |
| `g r a` | Choose a code action (**LSP**) | `CodeActions` |
| `g r r` | List references (**LSP**) | `FindReferences` |
| `g r i` | Go to the implementation (**LSP**) | `GotoImplementation` |
| `g r t` | Go to the type definition (**LSP**) | `GotoTypeDefinition` |
| `] d` | Go to the next diagnostic (**LSP**) | `NextDiagnostic` |
| `] D` | Go to the last diagnostic (**LSP**) | `LastDiagnostic` |
| `[ d` | Go to the previous diagnostic (**LSP**) | `PrevDiagnostic` |
| `[ D` | Go to the first diagnostic (**LSP**) | `FirstDiagnostic` |

## Visual modes

`v` selects characters, `V` lines and `Ctrl+v` a block: the same columns of several lines.
[Motions](#motions), [operators](#operators) and [text objects](#text-objects) work in all three.

| Key | Description | Action |
| --- | --- | --- |
| `Esc`, `Ctrl+c` | Go back to normal mode | `ExitVisual` |
| `v` | Select characters, or go back to normal mode if already doing so | `EnterVisual` |
| `V` | Select lines, or go back to normal mode if already doing so | `EnterVisualLine` |
| `Ctrl+v` | Select a block, or go back to normal mode if already doing so | `EnterVisualBlock` |
| `:` | Open the [command palette](#commands) | `OpenCommandPalette` |
| `o` | Move the other end of the selection | `SwapEnds` |
| `O` | Move the other side of a block; as `o` for other selections | `SwapSides` |
| `"` `<char>` | Use register `<char>` for the next yank, delete or paste | `NameRegister` |
| `x`, `Delete` | Delete the selection | `Delete` |
| `D` | Delete the selected lines, or from a block to the ends of its lines | `DeleteLines` |
| `X` | Delete the selected lines, or the block | `DeleteLinesOrBlock` |
| `C` | As `D`, and insert | `ChangeLines` |
| `S`, `R` | Delete the text of the selected lines and insert | `SubstituteLines` |
| `Y` | Yank the selected lines, or the block | `YankLines` |
| `s` | Delete the selection and insert | `Change` |
| `u` | Make the selection lowercase | `Lowercase` |
| `U` | Make the selection uppercase | `Uppercase` |
| `~` | Switch the case of the selection | `ToggleCase` |
| `r` `<char>` | Replace every selected character with `<char>` | `ReplaceSelection` |
| `p` | Replace the selection with a register, yanking what was selected | `PasteOver` |
| `P` | Replace the selection with a register, yanking nothing | `PasteOverKeeping` |
| `J` | Join the selected lines with a space between | `JoinSelection` |
| `g J` | Join the selected lines, changing no whitespace | `JoinSelectionAsIs` |

Only over a block:

| Key | Description | Action |
| --- | --- | --- |
| `I` | Insert before the block on all of its lines | `InsertBeforeBlock` |
| `A` | Insert after the block on all of its lines, or at their ends after `$` | `InsertAfterBlock` |

Typing over a block goes to all of its lines at once, and leaves one cursor. A block starts from the
primary cursor, dropping any others.

## View

In normal mode and the visual modes. These go by the primary cursor, and drop the others when they
move it.

| Key | Description | Action |
| --- | --- | --- |
| `Ctrl+d` | Go down half a page, or `<count>` lines | `HalfPageDown` |
| `Ctrl+u` | Go up half a page, or `<count>` lines | `HalfPageUp` |
| `Ctrl+f`, `PageDown` | Go down `<count>` pages | `PageDown` |
| `Ctrl+b`, `PageUp` | Go up `<count>` pages | `PageUp` |
| `Ctrl+e` | Scroll down `<count>` lines | `ScrollDown` |
| `Ctrl+y` | Scroll up `<count>` lines | `ScrollUp` |
| `H` | Go to the top line of the view, or to line `<count>` from it | `WindowTop` |
| `M` | Go to the middle line of the view | `WindowMiddle` |
| `L` | Go to the bottom line of the view, or to line `<count>` from it | `WindowBottom` |
| `z z` | Scroll the cursor's line, or line `<count>`, to the middle | `AlignCenter` |
| `z t` | Scroll the cursor's line, or line `<count>`, to the top | `AlignTop` |
| `z b` | Scroll the cursor's line, or line `<count>`, to the bottom | `AlignBottom` |

## Insert mode

| Key | Description | Action |
| --- | --- | --- |
| `Esc`, `Ctrl+c` | Return to normal mode | `ExitInsert` |
| `Left` | Go left | `InsertLeft` |
| `Right` | Go right | `InsertRight` |
| `Up` | Go up a line | `InsertUp` |
| `Down` | Go down a line | `InsertDown` |
| `Home` | Go to the start of the line | `InsertLineStart` |
| `End` | Go to the end of the line | `InsertLineEnd` |
| `Ctrl+w` | Delete the word before the cursor | `DeleteWordBack` |
| `Ctrl+u` | Delete to the start of the line | `DeleteLineBack` |
| `Ctrl+r` `<char>` | Insert register `<char>` | `InsertRegister` |
| `Tab` | Insert a tab or spaces | `InsertTab` |

`Ctrl+w` and `Ctrl+u` stop at where inserting began, and go past it when pressed again.

## Popups

| Popup | Key | Description | Action |
| --- | --- | --- | --- |
| Completion | `Enter`, `Ctrl+y` | Accept the completion | `AcceptCompletion` |
| Completion | `Tab`, `Down`, `Ctrl+n` | Select the next completion | `NextCompletion` |
| Completion | `Shift+Tab`, `Up`, `Ctrl+p` | Select the previous completion | `PrevCompletion` |
| Completion | `Ctrl+e` | Close the list | `CancelCompletion` |
| Hover | `Ctrl+d` | Scroll down | `ScrollHoverDown` |
| Hover | `Ctrl+u` | Scroll up | `ScrollHoverUp` |
| Snippet | `Tab` | Go to the next tabstop | `NextTabstop` |
| Snippet | `Shift+Tab` | Go to the previous tabstop | `PrevTabstop` |

## Commands

`:` opens the command palette, which searches every action. These names run one directly:

| Name | Description | Action |
| --- | --- | --- |
| `w`, `w!` | Save | `SaveBuffer` |
| `wa` | Save every file with unsaved changes | `SaveAll` |
| `wq`, `wq!`, `x` | Save, then close the window | `SaveAndClose` |
| `q`, `q!` | Close the window, without saving | `CloseWindow` |

Anything else, such as `:e`, `:qa` or `:wqa`, is an ordinary search of the palette, so look at what
it found before pressing `Enter`. Closing the last window
loses unsaved changes. To add a name, use the builder's catalog of aliases:

```rust
builder.catalog_mut::<CommandAlias>().set(CommandAlias::to::<FormatBuffer>("fmt"));
```

## Registers

| Register | Holds |
| --- | --- |
| `"` | The last yank or delete, which `p` pastes |
| `0` | The last yank |
| `1` to `9` | The last deletes of a line or more, newest first |
| `-` | The last delete within a line |
| `a` to `z` | What was put there; `A` to `Z` add to it |
| `+`, `*` | The system clipboard and the primary selection |
| `_` | Nothing: a delete into it is not kept |

## Differences from Neovim

Not here:

- Ex commands but for the names [above](#commands). Go to a line with `42 G`.
- Macros, marks and folds.
- Replace mode, sentences, and sentence and tag objects.
- `Ctrl+a` and `Ctrl+x` over a selection.
- `g n`, `g i`, `g q`, `U`, `Z Q` and `Ctrl+^`, and `Ctrl+t`, `Ctrl+d`, `Ctrl+o` and `Ctrl+h` in
  insert mode.
- `r` `Enter`, which would split the line.
- Offsets after a pattern, such as `/foo/e`.

Different:

- Undo puts the cursor back where it was before the change, and redo where the change ended.
- `>` and `<` go to a whole number of steps, as with `shiftround`, and leave lines of only
  whitespace alone. Over a block they shift by exactly that much, as in Neovim.
- `%` does not skip brackets in strings.
- `.` after `p` over a selection repeats the change before it.
- `.` repeats what was deleted back while inserting as a number of characters on the cursor's line.
  Neovim repeats the keys, which can take more, or go on to another line. Whitespace deleted after
  the cursor is not repeated when a line break was typed too.
- `g v` selects the same lines and columns as before, wherever edits since have moved the text.
- `n` repeats the last search made in the buffer, not one made in another.
- `Enter` in insert mode drops the whitespace before the cursor and keeps what is after it.
- `Home` and `End` in insert mode do not split the insert when the cursor is already there.
- `Esc` right after a `c` that left only indentation on the line removes it, not only after `c c`.
- `J` does not remove comment leaders, and with a count does nothing on the last line.
- `.` changes nothing when it repeats a change over a search that finds no match.
- Growing a selected string takes both its quotes, even with escaped quotes inside.
- `#` over a selection that ends its line goes to the nearest match before it.
- `p` of text within a line, over selected lines, leaves the cursor at its start.
- Patterns are Rust regular expressions and use smart case.
- A pasted block is as wide as its widest line, even if it was taken from a wider one.
- A file's final newline is not a line, so an empty last line cannot be told from one. After `o`
  `Esc` at the end of a file without a final newline, the cursor goes back to the line before.
- A key with no binding after an operator is ignored, and the operator keeps waiting.
- An operator or object whose count runs out of text does nothing. Neovim moves the cursor first.

## Testing against Neovim

The tests play keys here and compare the text, cursor and register after each command with what
Neovim did, recorded in `src/tests/recorded.json`. They do not need Neovim.

After changing the cases, record them again:

```sh
KEYDO_RECORD_NEOVIM=1 cargo test -p keydo_vim_movement --lib
```

To look for new differences, play random commands in the `nvim` on your `PATH`:

```sh
KEYDO_FUZZ_SEED=1 cargo test -p keydo_vim_movement --lib -- --ignored --nocapture
```
