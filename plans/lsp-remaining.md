# Language server integration — what is left

Companion to `plans/lsp.md`, which is the design. This is the ledger: what shipped, what did
not, and what order the rest should go in.

## Working

Diagnostics, end to end and verified on screen: servers start on buffer open, keyed by a root
found from an ordered marker list so a workspace shares one instance. Positions convert
UTF-16↔char. Diagnostics land as marks and survive edits, render as inline range highlights
with the message on a virtual line, and show as signs in the margin and counts in the
statusline. A floating panel says what a server is doing until it can answer.

Beyond diagnostics: goto definition, hover, and document formatting. Servers are asked what
they can do and not asked for what they never offered, are asked for diagnostics rather than
waiting to be pushed when they serve them, and are wound down with `shutdown`/`exit` when their
last document closes.

Find references lists every use of a symbol in a floating picker — `path:line:column` per row,
the picker's own file preview showing what is at the selected one — and Enter jumps the window
that asked.

Rename works across the workspace: a centred floating prompt takes the new name, and the
`WorkspaceEdit` that comes back is applied in order — through the editor showing a file when
one has it open, so the change is undoable, and on disk when nothing does. Renaming a module
renames its file, and a buffer whose file moved is pointed at the new path.

Core gained: `ClosedBuffer`, an idle signal, inline range highlights in `DecorationSink`, a
dispatch that does not address a window for events that are not about one, a repaint that is
not an event, a keymap checked when the editor is assembled rather than when it starts, and
plugins that say what they cannot work without.

## Not built

### Features

| Feature | Also needs |
|---|---|
| code actions | the workspace edits they produce are done; the picker now exists |
| completion | a popup, filtering, and requests on every keystroke rather than on idle |
| inlay hints | inline virtual *text* with reflow (below) |
| signature help | a popup |

Code actions want the list find references now has. Goto wants it too, for the definitions it
still throws away.

### Inline virtual text with reflow

`DecorationSink` gained inline range highlights for diagnostics. Inlay hints need inline
virtual *text*, which changes where the real text sits. `plans/decorations.md` deliberately
left reflow unexposed for want of a consumer; inlay hints are that consumer, and nothing else
is asking.

### Incremental document sync

`didChange` sends the whole document per keystroke. Incremental needs each change in pre-edit
line/UTF-16 coordinates, which means emitting them from the commit path rather than
reconstructing after the fact. Fine at current file sizes; not fine on a large file with a slow
server, and the server tells us which it wants — `Capabilities::sync` is already read and
currently ignored.

### Plugin config accessor

The plugin reads the merged `languages.toml` itself and owns its schema, which works and keeps
core free of language-server types. `plans/lsp.md` sketched `plugin_config` /
`language_plugin_config` on the loader instead. One consumer is not a seam; the second plugin
to want typed config out of `languages.toml` is the reason to build it.

## Known rough edges

- **Goto takes the first of several definitions.** Trait implementations and macro expansions
  legitimately have more than one. `goto::all_targets` keeps them all and find references now
  shows a list, so this is a wiring job rather than a missing piece.
- **Goto's column is the server's UTF-16 column, used as a character column.** They agree for
  ASCII, which is where definitions overwhelmingly land; converting properly needs the target
  file's text, which is not open yet at that point.
- **One formatter per buffer.** If two attached servers both offer formatting, the first is
  used rather than both — but which is "first" is the order they appear in `languages.toml`,
  which is not a deliberate preference.
- **One file open in two windows is two buffers here and one document to the server.**
  Each `kdc` client opens its own buffer for a path, but a server has exactly one document per
  URI. Only the first buffer sends `didOpen`, so the server holds whichever buffer edited last,
  and the other window shows diagnostics computed against text it does not have. Editing in
  both windows makes their versions interleave. Verified, not theoretical. The fix is not in
  this plugin: two views of one file should share a buffer, which is a core question.
- **A server that fails to start is retried on the next buffer open**, with no backoff and no
  memory of having failed.
- **Goto, hover and formatting do not retry a server that says "not now".** The diagnostics
  pull re-asks on `ContentModified` and `ServerCancelled`; these three report the refusal as an
  error instead, which reads as the feature being broken while the server is merely busy.
- **A server that says "not now" to find references is reported as an error**, the same as
  goto, hover and formatting above.
- **Every plugin with a floating picker writes its own launcher.** `spawn_float` here is the
  seventh copy of "build a `kdc --action` command, add the server and origin window, run it in
  a pane"; `mount` is the third copy of "make the widget, focus it, subscribe to
  `PickerRefresh`". Both belong in `keydo_picker`. Moving them touches five plugins, which is
  why it is its own change and not this one.
- **`ColumnSpec::header` is never rendered.** Every picker passes column headers and no picker
  shows them.
- **The file preview reads disk, so a modified open file previews stale.** The line numbers a
  server gives are the buffer's — it is told about every edit — so the preview centres on the
  right number in the wrong text until the file is saved. The jump itself is unaffected. The
  fix belongs in `keydo_picker`, where file search and the git pickers have it too.
- **The references picker filters on `path:line:column` only.** Filtering on the code itself
  would mean reading every file up front, which is what the preview exists to avoid.
- **Pushed and pulled diagnostics overwrite each other.** rust-analyzer uses both channels for
  the same file under the same name: `textDocument/diagnostic` answers with its own analysis
  (`source: "rust-analyzer"`) and `publishDiagnostics` carries `cargo check` (`source:
  "rustc"`). Measured on one type error: the push is two diagnostics with the secondary
  "expected due to this", the pull is one, worded differently. `apply_diagnostics` clears every
  mark for a server before extending, so whichever lands last erases the other — a save
  squiggles the cargo errors and the next idle pull wipes them. Clippy lints only ever arrive
  by push, so they are wiped every time. The marks need to be keyed by channel as well as
  server, so a pull replaces only what was pulled.
- **Server settings only travel in `initializationOptions`.** Nothing answers
  `workspace/configuration`, and the capability is not declared, so a server that reads its
  settings by asking rather than by being told at startup gets nothing. rust-analyzer is told,
  which is why this is not blocking anything yet.
- **A rename does not check that the buffers it edits have not moved on.** Formatting refuses
  edits whose base epoch is stale; rename only refuses edits that no longer fit. The window is
  small — an answer arrives in milliseconds — but it is not nothing.

## Sequence

1. Code actions, which are a picker away now that workspace edits are done.
2. Goto onto the same picker, so several definitions are offered rather than the first taken.
3. Incremental sync, honouring `Capabilities::sync`.
4. Completion — the largest piece by a distance, and the one most worth getting right rather
   than getting soon.
5. Inline virtual text, then inlay hints.
