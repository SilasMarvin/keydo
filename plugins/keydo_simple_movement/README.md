# keydo_simple_movement

Movement without modes for Keydo. Typing always inserts, `Shift` with a motion selects, and the
usual keys copy, cut, paste, undo and save.

Set `SimpleMovementFactory` as the movement in `GlobalConfig` and add `SimpleMovementPlugin` with the
plugins it requires. [Configuration](../../docs/guides/configuration.md#movement) covers this, and
how to bind your own keys or remove these.

Keys in one cell are alternatives. The Action column names the type to bind.
[`install_default_keymap`](src/lib.rs) shows where each one that belongs to another plugin is
imported from.

## Movement

Many macOS terminals send `Alt+Left` and `Alt+Right` as `Alt+b` and `Alt+f`, so both are bound.

| Key | Description | Action |
| --- | --- | --- |
| `Left` | Move left | `MoveLeft` |
| `Right` | Move right | `MoveRight` |
| `Up` | Move up a row | `MoveUp` |
| `Down` | Move down a row | `MoveDown` |
| `Ctrl+Left`, `Alt+Left`, `Alt+b` | Move to the start of the previous word | `MoveWordLeft` |
| `Ctrl+Right`, `Alt+Right`, `Alt+f` | Move to the end of the next word | `MoveWordRight` |
| `Home` | Move to the first character of the line, or to its first column from there | `GotoLineStart` |
| `End` | Move to the end of the line | `GotoLineEnd` |
| `PageUp` | Move up a page | `MovePageUp` |
| `PageDown` | Move down a page | `MovePageDown` |
| `Ctrl+Home` | Move to the start of the buffer | `GotoBufferStart` |
| `Ctrl+End` | Move to the end of the buffer | `GotoBufferEnd` |

## Selection

| Key | Description | Action |
| --- | --- | --- |
| `Shift+Left` | Select left | `SelectLeft` |
| `Shift+Right` | Select right | `SelectRight` |
| `Shift+Up` | Select up a row | `SelectUp` |
| `Shift+Down` | Select down a row | `SelectDown` |
| `Ctrl+Shift+Left`, `Alt+Shift+Left` | Select to the start of the previous word | `SelectWordLeft` |
| `Ctrl+Shift+Right`, `Alt+Shift+Right` | Select to the end of the next word | `SelectWordRight` |
| `Shift+Home` | Select to the first character of the line, or to its first column from there | `SelectToLineStart` |
| `Shift+End` | Select to the end of the line | `SelectToLineEnd` |
| `Shift+PageUp` | Select up a page | `SelectPageUp` |
| `Shift+PageDown` | Select down a page | `SelectPageDown` |
| `Ctrl+Shift+Home` | Select to the start of the buffer | `SelectToBufferStart` |
| `Ctrl+Shift+End` | Select to the end of the buffer | `SelectToBufferEnd` |
| `Ctrl+a` | Select the whole buffer | `SelectAll` |
| `Esc` | Clear the selection, leaving one cursor | `ClearSelection` |

## Editing

With nothing selected, `Ctrl+c` and `Ctrl+x` take the cursor's whole line, and pasting it puts it
above the line the cursor is on.

| Key | Description | Action |
| --- | --- | --- |
| `Ctrl+c` | Copy to the system clipboard | `Copy` |
| `Ctrl+x` | Cut to the system clipboard | `Cut` |
| `Ctrl+v` | Paste from the system clipboard, replacing the selection | `Paste` |
| `Ctrl+z` | Undo | `Undo` |
| `Ctrl+y`, `Ctrl+Z` | Redo | `Redo` |
| `Ctrl+s` | Save the buffer | `SaveBuffer` |
| `Ctrl+Backspace`, `Alt+Backspace` | Delete the selection, or back to the start of the word | `DeleteWordLeft` |
| `Ctrl+Delete`, `Alt+Delete`, `Alt+d` | Delete the selection, or to the end of the word | `DeleteWordRight` |
| `Tab` | Indent the selected lines, or insert a tab if the selection is within one line | `Indent` |
| `Shift+Tab` | Unindent the selected lines | `Outdent` |
| `Ctrl+/`, `Ctrl+7` | Comment or uncomment the selected lines | `ToggleComments` |

`Ctrl+Z` is `Ctrl+Shift+z`. A terminal without the kitty keyboard protocol sends it as `Ctrl+z`, which
undoes, so use `Ctrl+y` there. Such a terminal also sends `Ctrl+/` as `Ctrl+7`, so both are bound.

## Popups

These keys come before the editor's while the popup is open.

### Completion list

| Key | Description | Action |
| --- | --- | --- |
| `Enter`, `Tab` | Insert the selected completion | `AcceptCompletion` |
| `Down`, `Ctrl+n` | Select the next completion | `NextCompletion` |
| `Up`, `Ctrl+p` | Select the previous completion | `PrevCompletion` |
| `Esc` | Close the list | `CancelCompletion` |

### Snippet

These apply while a snippet has tabstops to fill.

| Key | Description | Action |
| --- | --- | --- |
| `Tab` | Select the next tabstop | `GotoNextTabstop` |
| `Shift+Tab` | Select the previous tabstop | `GotoPrevTabstop` |
