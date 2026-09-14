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

Code actions offer what a server can do where the selection is — quickfixes for the
diagnostics under it, and the refactors that apply there — in the same floating picker, and the
chosen one's `WorkspaceEdit` goes through the same path a rename's does. The list is asked for
without its edits and the chosen one is filled in by `codeAction/resolve`, so a server builds
one edit rather than all of them. The titles cross to the picker and the offers stay parked, so
a row names its action rather than carrying it.

Symbol search, both ways, through one picker. `Leader s` lists what is in this file — the
server's tree flattened depth first, so the list reads in the order the file does — and
`Leader S` searches the project, where every keystroke is a new question for the server and the
picker starts empty. Both preview the file around the symbol and jump the window that asked.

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
| completion | a popup, filtering, and requests on every keystroke rather than on idle |
| inlay hints | inline virtual *text* with reflow (below) |
| signature help | a popup |

Goto still wants the list find references and code actions have, for the definitions it throws
away.

### Running a server's commands

`workspace/executeCommand` is unbuilt, so an action that is a `Command` rather than an edit is
dropped rather than offered. rust-analyzer declares no `executeCommandProvider` at all, so
nothing is lost with it; a server that offers real work this way is what would make it worth
building. `codeAction/resolve` *is* built, which covers the other way a server defers.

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
- **One diagnostic found on both channels is shown twice.** rust-analyzer answers a pull with
  its own analysis and pushes what `cargo check` found, and a type error is found by both front
  ends: two marks on one span, and a count of 2 for one mistake. Measured — a single `let x:
  i32 = "s"` reads as two errors and a hint, the hint being rustc's "expected due to this",
  which is worth having. helix shows both too and has no dedupe anywhere in its tree, which is
  why this ships as it is. If it grates, dropping a pushed diagnostic whose start and code a
  pulled one already covers goes in behind the same key with no rework.
- **A pushed diagnostic outlives the mistake it describes.** `cargo check` runs on save, so a
  fix applied to an open buffer leaves its pushed error on screen until the next one. Measured:
  taking the "Import `HashMap`" action inserts the `use` and the `cannot find type` error stays
  until saving. Keeping the two channels apart is what makes this visible — a pull used to wipe
  the stale push along with everything else — and it is what every client that reads both does.
- **A workspace symbol that will not say where it is is dropped.** The newer `WorkspaceSymbol`
  may name only a file and wait for `workspaceSymbol/resolve` before giving a range. Nothing
  resolves those, and a row that cannot be jumped to is worse than no row. rust-analyzer always
  sends the range, so nothing is lost with it.
- **A document symbol's nesting is not shown.** The tree is asked for and flattened, so a
  struct's fields follow it in file order, but nothing says which is inside which. Indentation
  was the obvious answer and it is wrong the moment the list is filtered, when what is left
  carries indentation relative to parents that are no longer on screen.
- **Code actions are listed in the order the server gave them.** helix re-sorts into VS Code's
  ranking — quickfix first, then refactor.extract and the rest by kind, then whether the action
  fixes a diagnostic, then `isPreferred`. Not copied, on measurement: rust-analyzer already
  puts quickfixes above refactors, and it sets `isPreferred` on nothing, so the protocol's one
  relevance signal is absent and a kind sort would be the client re-ranking a list the server
  ranked deliberately. A second server that orders badly is the reason to revisit it.
- **A code action's context diagnostics come from the last publish, not the buffer.** They are
  the server's own wire diagnostics, which is what the protocol asks for, but their ranges are
  from before any edit since. rust-analyzer computes assists from the position and does not
  read them; a server that does would offer the wrong quickfix on an edited buffer.
- **Server settings only travel in `initializationOptions`.** Nothing answers
  `workspace/configuration`, and the capability is not declared, so a server that reads its
  settings by asking rather than by being told at startup gets nothing. rust-analyzer is told,
  which is why this is not blocking anything yet.
- **A rename does not check that the buffers it edits have not moved on.** Formatting refuses
  edits whose base epoch is stale; rename only refuses edits that no longer fit. The window is
  small — an answer arrives in milliseconds — but it is not nothing.

## Sequence

1. Goto onto the same picker, so several definitions are offered rather than the first taken.
2. Incremental sync, honouring `Capabilities::sync`.
3. Completion — the largest piece by a distance, and the one most worth getting right rather
   than getting soon.
4. Inline virtual text, then inlay hints.
