# Architecture

Keydo runs a Rust program assembled by the editor author. The [starter](../crates/keydo_cli/starter/src/main/helix.rs)
and [full example](../example_config/src/main.rs) each choose a movement factory, a
multiplexer, plugins and keymaps. Cargo links those dependencies into the server binary.

## Crates

Each crate owns one concern, so a plugin depends on the API it uses and nothing that serves it.

- [`keydo_core`](../crates/keydo_core) owns the plugin API, the editor model (buffers,
  windows, widgets, keymaps, actions, events), loading compiled grammars and the
  [engine](../crates/keydo_core/src/engine/mod.rs) that runs them: the `Engine` event loop with its
  `EngineHandle`, and the file watcher that reloads buffers changed on disk. Its
  [`EditorBuilder`](../crates/keydo_core/src/editor/mod.rs) builds the `Editor` an engine runs.
  It has no transport, so a plugin builds and tests against it alone.
- [`keydo`](../crates/keydo) owns what an editor binary needs beyond that: the tarpc server and
  its accept loop, the render diff sent to each client, fetching and building grammars, the
  health report and installing logging. An editor's `main` depends on it.
- [`keydo_server_common`](../crates/keydo_server_common) owns the RPC protocol, socket paths,
  log line format and log file that `keydo` and `kdc` share. Its frames and cursor are its own,
  which `keydo` builds from core's, so `kdc` builds without the engine. An action crosses as its
  command line.
- [`keydo_types`](../crates/keydo_types) owns Keydo's ids and the data the engine and `kdc`
  exchange: window, buffer and server ids, a client's environment and the cursor style. Each
  crosses the wire as itself.
- [`keydo_loader`](../crates/keydo_loader) owns Keydo's directories and finding a
  workspace's root, which core, `keydo` and `kdc` all need.
- [`keydo_stdx`](../crates/keydo_stdx) owns text and system utilities with no Keydo types, which
  the other crates and several plugins share.
- [`keydo_cli`](../crates/keydo_cli) is `kdc`: the terminal client, `--setup` with its starter
  editor, and `--install`.

## Clients and workspaces

`kdc` selects a workspace from the first file or the current directory and derives a
numeric server ID from its canonical path. An explicit `--server` overrides that choice.
The client connects over a Unix socket, starting `keydo_user_instance` from `PATH` if
necessary. Each client has its own window and callback socket. It sends its environment when
it connects, and the server runs the multiplexer in that environment, since the server can
outlive the pane it was started from. A picker's panes use the environment of the window that
opened it while that window is open. The server owns the buffer store, plugin instances and
file watcher. The last disconnection shuts it down even if a buffer has unsaved changes.
It also stops if no client connects within five seconds, as when the pane that started it closes
first.

The two directions of the RPC protocol are defined in
[`keydo_server_common`](../crates/keydo_server_common/src/lib.rs):

- **Server:** a full terminal buffer or a diff, cursor information and terminal writes.
- **Client:** terminal events.

The `keydo` crate serves them: it accepts each client, connects its callback socket and hands the
[engine](../crates/keydo_core/src/engine/mod.rs) in `keydo_core` a `WindowClient` that renders, exits
and writes to the terminal over RPC. The engine owns the loop and knows nothing of sockets; it
awaits each of those three calls inline. A tool using `--action` with both `--server` and `--window`
connects to an existing server for a single request.

The workspace lockfile keeps the CLI and example on the same dependencies. An
independently built editor resolves its own dependencies. The wire format includes
serialized Ratatui cells and Crossterm events, so incompatible representations can
fail during a session. Check both directions with a separately built editor when
changing these types. Rebuild both binaries and restart the workspace server together.

## Saving files

Every save to a buffer's current path goes through
[`request_save`](../crates/keydo_core/src/buffer/save/mod.rs), which
takes the buffer and an optional `then`: an `AfterSave`, naming an action and the window to run
it in. Save, Save All, the buffer list and Save As to the current path call it. It applies the
whitespace cleanups, takes a snapshot of the resulting revision and queues it on a worker. With
[format-on-save](#formatting), it takes the snapshot first, and the cleanups join the format. Once
the file is written, the worker dispatches `BufferSaved` and then `then`. A failed write sends a
`UserNotification` instead and drops `then`. Both come from the worker, so they queue behind
input already waiting.

Save-then-quit chains the quit as the continuation, so the window closes only once its text is
on disk. Bind it with a typed request, which fails if its params cannot be encoded:

```rust
let close = ActionRequest::typed::<CloseWindow>(CloseWindowArgs::default())?;
layer.bind::<EditorNormal>().action_with::<SaveBuffer>(SaveBufferArgs::then(close)).keys("Ctrl+q");
```

Or run `keydo_core_actions.save_buffer --then keydo_core_actions.close_window` in the command
palette.
The action is resolved when the save is requested, so a mistyped one fails before anything is
written. A scratch buffer prompts for a filename first, and its `then` runs once Save As writes.
The `kdc --action` client returns as soon as the server queues a request.

Before taking the snapshot, a save trims trailing whitespace from each line and ends the text
with the buffer's line ending, as `Buffer::format_config` says. Trimming never removes a line
break or joins a bare CR to the next line's LF. Both are off by default. The first of these to
set one wins:

1. `.editorconfig` (`trim_trailing_whitespace`, `insert_final_newline`)
2. The language's `editor.format`
3. `EditorConfig::format`

The bundled Markdown language turns trimming
off, since trailing spaces are hard line breaks, but as with every language setting a project
`.editorconfig` that says `[*] trim_trailing_whitespace = true` overrides it. The buffer reads
its `.editorconfig` when the file is opened, reloaded or saved to a new path; the editor and
language config are read when the save is requested. The cleanup is one revision no window
made, so one undo takes it back and leaves what was typed. Text that needs no cleanup adds no
revision.

Writes to a buffer are serialized. A newer save to the same file replaces a
queued snapshot, even if the newer write fails, and inherits its `then`, which
runs after the newer write. Reloading the file silently discards any queued snapshot and
its `then`. Save As finishes a queued save to the original path before writing
the new file. Edits made after a snapshot stay unsaved.

Each successful write dispatches `BufferSaved`. Its `SavedFile` payload names
the path written. A worker can report a save after the buffer has changed
paths. Use `saved.is_current(&buffer)` before acting on the live buffer.

The writer encodes the snapshot in a temporary file beside the destination and
checks for external changes before replacing it. Replacement preserves Unix mode
bits. The new file inherits its owner and group from creation and does not copy
ACLs or extended attributes from the original. For hard links, the writer keeps
a backup and writes in place so all names still refer to the same file. If
rollback fails, the error includes the path to the backup.

[`SaveAs`](../plugins/keydo_core_actions/src/save/mod.rs) prompts for a path or accepts
one as an argument. Relative paths start in the file's directory, or the working
directory for a scratch buffer. Saving to the current path is a plain save. Once
confirmed, Save As to a new path runs synchronously on the editor loop. It writes
the text cleaned up as the destination's `.editorconfig`, language and the editor
ask for, and applies that cleanup to the buffer only once the write succeeds.
`BufferSaved` follows the cleanup's `BufferEdited` and the `BufferRetargeted`.
A slow write blocks input in every connected window. On failure the buffer keeps
its original path and text. The prompt shows the error and stays open so the
user can retry.

Save As uses the destination's `.editorconfig` charset when specified. A byte
order mark takes precedence, as it does when opening a file. When saving UTF-16
without a charset declaration, Keydo adds a byte order mark so the copy can be
reopened. If the text cannot be encoded, the destination and the buffer's
settings stay unchanged. After a successful write, indentation and new line
breaks follow the new path's settings. Existing line breaks stay intact.

[`SaveTarget`](../crates/keydo_core/src/buffer/save/target.rs)
refuses a different destination held by an open buffer or shared by multiple
hard links. Overwrite confirmation applies only to the file inspected when the
prompt appeared. The destination must still be available when the user confirms.
After writing the file, Keydo updates the shared buffer's path and keeps its ID
and undo history. `BufferRetargeted` reports the previous path as `None` on a
scratch buffer's first save. Each path change advances `Buffer::source_generation()`
even when the text is unchanged. Plugins that apply edits asynchronously can
check it alongside the buffer ID and text revision before applying a result.

Closing a window neither requests a save nor waits for background writes. A
client that exits before a write finishes can miss its notification.

### Formatting

A plugin implements `Formatter` and registers names for it with
`registrar.register_formatter(name)`, and a language names one in `editor.format.formatter`.
Building fails on a name nobody serves; a name another plugin serves already fails the second
plugin's setup. `keydo_lsp` serves `lsp`, which
formats with the buffer's language server; a language with a server does not use it until its
`formatter` says `lsp`.
`editor.format.on_save` on the language, then `EditorConfig::format.on_save`, turns
format-on-save on; it is off by default. A save waits `FormatConfig::timeout`, 2 s by default,
for the answer.

`Formatter::format` runs on the main loop and must not block. It gets a `FormatRequest` with the
formatter's name, the text and its epoch, and a `FormatReply` it may send from any thread:
`formatted` with the whole new text, or `failed` with a sentence saying why, which follows "Saving
a.rs unformatted." or "a.rs not formatted." in the notice. Dropping the reply fails the format. A
save takes its snapshot without cleanups, then:

- an answer after the timeout is ignored, as is any outcome for a format a later one replaced;
- an answer for the text as it was asked for is applied with the cleanups as one revision no
  window made, then written; cursors and marks stay on their text;
- a failure or timeout writes the text with the cleanups, as a save without a formatter does,
  and tells the user why;
- an edit made while formatting overrides any outcome: the text is written as it was when
  saved, without cleanups, and the user is told it was saved unformatted.

`then` runs after a successful write. A second save
of the same text while the first formats runs its `then` after the same write; one after an edit
takes over the first save and its `then`s. Reloading the file drops a pending or queued save and
tells the user. Save As writes a pending save to the old file unformatted, as stopping the server
does, and the new file is not formatted.

`keydo_core_actions.format_buffer` formats the active buffer without saving or cleaning up, as an
edit made in its window, so undo restores its selection. It keeps nothing pending: a save and a
Format Buffer may overlap, and whichever lands second finds the text changed and only tells the
user. A failure, a timeout or a window that no longer shows the buffer drops the format and tells
the user too.

### Stopping the server

When the run loop ends, every buffer's queued save is written on the loop before the server
stops, since a stopping tokio runtime drops writes yet to start; so is a save still formatting,
unformatted. No `then` runs.

## Registration

The [builder](../crates/keydo_core/src/editor/mod.rs) assembles an editor in stages, and `build`
returns an `Editor`. `keydo::run` takes the function that builds it, installs the logging
subscriber, calls it and serves the `Editor` in an `Engine`.
Logging is installed first, so a warning the builder or a plugin's `setup` logs, such as a missing
theme with a fallback, reaches the log.

1. `EditorBuilder::new` sets the leader key and registers linked widget and attachment
   actions. The [registration macros](../crates/keydo_core/src/action/macros.rs)
   submit handlers to `inventory` at link time.
2. `add_plugin` rejects duplicate plugin types. It registers that plugin’s actions
   before calling `Plugin::setup` with a registrar. Setup can install keymaps,
   listeners and rendering providers.
3. `build` checks mode IDs, action ownership and keymaps. The typed builder also
   requires every plugin named in `Plugin::Requires` at compile time. Calling
   `unchecked()` moves that requirement to runtime so a configuration can add plugins
   conditionally.

Themes, languages and other named definitions live in a
[`Catalog`](../crates/keydo_core/src/catalog/mod.rs) per type, which starts with what Keydo
bundles. Plugins edit catalogs in `setup` and the editor's `main` edits them on the
builder, both through `catalog_mut`, in program order. `build` validates every catalog
and freezes them into the `GlobalRuntime`, so a plugin reads them from the runtime
rather than in `setup`. `keydo_core` defines the themes and languages; `keydo_lsp`
defines the servers, and a language refers to them by name. Core never reads those names.

Plugins register entries for core to call with `register_formatter`, `register_gutter`,
`register_decoration` and `register_layout`, each under a name unique to its kind. A name is a
stable identifier reserved for config, made of lowercase words joined by dots, such as
`lsp.inlay_hints`; a malformed name, or a second registration of one, fails the plugin's setup.
Core queues a format request as a `DispatchMessage::Request`, and once the current handler
returns the engine hands it to the plugin's `Formatter` impl, which answers or fails through the
request's reply, later and from any thread. The result comes back as a `DispatchMessage::OnLoop`:
a closure core sent itself, which the engine runs on its loop as it would an event. A gutter,
decoration or layout is a value core calls while it lays out or draws; it reads only what the
plugin published, never the plugin. `build` freezes them in registration order, so drawing takes
no lock.

Only the editor knows its languages, so `kdc --grammar` and `kdc --health` run
`keydo_user_instance` with `--fetch-grammars`, `--build-grammars` or `--health`. It does
the job and exits without serving a workspace.

An action targets plugin state, a widget, or an attachment. Use
`register_action!(A, handler)` for plugin and attachment actions. Widget actions use
`register_action!(A, in Mode, handler)` or `register_action!(A, in *, handler)`.
These forms implement `WidgetActionIn` for the supported modes. The compiler can
then reject a typed binding for an incompatible widget or mode. String sequences
are parsed when the configuration runs. An invalid string passed to `.keys()`
panics during construction, so editor projects should test their builder.

## Input and widgets

A window tracks focusable widgets on a focus stack. Each has a nonempty mode stack
and each mode names its widget type. Render-only widgets can draw and listen for
events. See [Rendering](rendering.md) for scoped contexts and the layout contract.

Keymaps match the focused widget and its attached floats. A partial sequence waits
for another key. For example, the full configuration binds `j k` in insert mode,
so a single `j` waits for the next key. See the
[pending key state machine](../crates/keydo_core/src/window/pending_keys/mod.rs).
`Ctx::key_continuations` lists the keys that can come next, which `keydo_which_key` draws.

A widget action can wait for the next key, as `f` does for the character to find. Its
[claim](../crates/keydo_core/src/window/claim.rs) gets that key before the keymap, unless one is typed
while focus is elsewhere, and can wait for another. An action that takes one of several
[choices](../crates/keydo_core/src/action/key_choices/mod.rs) has them listed by `Ctx::key_continuations`.

A matched binding can run an inline function or invoke a registered action.
`WidgetDispatch` can target:

- the focused or main widget
- the most recent matching focus entry
- a specific widget or attachment

Dispatch checks that the target still exists and can handle the action in its current mode.

## Dispatch ordering

Everything reaches the engine's loop as a message on one channel: keys and other terminal
input, `kdc --action` requests, what the file watcher finds, and what code sends with
`DispatchBus`. Code that handles one message often sends more: picking a completion sends the
edit, `j k` sends leaving insert mode and then a save, an edit sends `BufferEdited`.

What the bus sends is one of two kinds, and the kind decides the order. An **event** reports what
has happened (`BufferEdited`, `BufferSaved`; a redraw is ordered as one). An **action** asks for
something to be done: an action for a window, a client action, a setting change.

**Guarantees** (enforced in the `Engine`'s loop, `Runner::run_batch` and the engine's `ordering`
module), for what code on the loop sends — a handler, a settle, a widget's `Drop`, the engine
announcing edits:

- Events are handled in the order sent. Edits reach `BufferEdited` handlers in the order they
  were made.
- Every event is handled before the next action starts, so no action runs while a handler has
  yet to hear what the last one did. A handler that edits and sends an action has the edit
  announced before that action runs.
- An action is handled with everything it leads to — the events it causes, and the actions sent
  while it and they are handled — before the action sent after it. A handler that sends A then B
  gets A, all A leads to, then B: `j k` saves what leaving insert mode left behind, as typing the
  two keys would.
- All of it is handled before the next queued message. A key's consequences are all in place
  before the next key is read, so typing ahead never runs against a state the earlier key had
  not finished making.
- What is sent from anywhere else (a spawned task, an LSP reader, a worker thread) is queued
  behind everything already sent, as input is. Such a result was asked for against an earlier
  state and checks it is still current (an epoch, a generation) before it acts.
- Nothing chooses between the two: where the sending code runs decides. The engine's task holds a
  `tokio` task-local naming its loop for its whole life; the sink checks it is its own. A
  `DispatchBus` carries no ordering of its own: a bus stored in a struct and used both on the loop
  and from a worker gets both, and moving a send into `tokio::spawn`, `spawn_blocking` or a thread
  queues it behind input.
- Windows are painted once the batch and everything it led to is handled, and every
  `PAINT_EVERY` sent messages in between, so a burst of reactions still draws.

**Failure behaviour:** a chain of sends `MAX_DEPTH` deep from one queued message (a handler that
sends what it handles) logs an error and gives way: the next waiting action, when it is events
that keep coming, and the next queued message are handled before the chain goes on, and again
every `MAX_DEPTH` sends after that. Nothing is dropped and events keep their order, so input is
slowed but never stops; what is let through runs before the chain has finished, so the other
guarantees do not hold for it. Many messages sent by one handler are not a chain and never give
way.

**Constraints:**

- A handler cannot see the outcome of what it sends; it runs after the handler returns. Work
  that must wait for an asynchronous result (format, then save) chains the next step in the
  handler for the result, not in the queue.
- An event that asks for something is still ordered as an event: ahead of every waiting action.
  A request that must take its turn among actions is sent as an action.
- An action carrying the epoch it was made against is dropped as stale when a handler for an
  event edits the buffer first; the two changes were made against the same text.

## Settings (changing the config while keydo runs)

The config is compiled into the user's binary, so a change made while keydo runs lasts for the
session only. Each part of `GlobalConfig` that can change has an action in
`keydo_core_actions::settings`: `SetTheme` takes a theme name, `ToggleSoftWrap` a `Switch` (`on`,
`off` or `toggle`), `SetScrolloff` a `u16`, and so on. A binding names the action and its typed
params:

```rust
layer.bind::<EditorNormal>().action::<ToggleSoftWrap>().keys("Leader w");
```

From the palette or `kdc --action` the same action reads its params as typed:
`keydo_core_actions.toggle_soft_wrap on`.

Each is an ordinary plugin action that is also a `keydo_core::settings::SettingAction`, whose
`apply(params, &mut GlobalConfig) -> bool` makes its change. Running it sends a `SettingChange`
with `DispatchBus::configure`, which is the one way to change the config; code outside a handler
(the theme picker previewing a theme) sends `SettingChange::new::<SetTheme>(name)` the same way.

The config and the runtime built for it live in a `keydo_core::live_config::LiveConfig`, an
`ArcSwap` of a `ConfigSnapshot { config, runtime, revision }`.

**Guarantees** (enforced in the `Engine`'s loop, `Runner::configure`, and `LiveConfig`):

- Nothing stores a config or a runtime. A handler context and a frame each load one
  `ConfigSnapshot` when they start, and `ctx.config()` / `ctx.runtime()` read it, so each sees
  one consistent config throughout. Anything that reads later (a preview worker) clones
  `ctx.live_config()` and loads it each time it needs one.
- Only the engine's loop changes the config: `LiveConfig::new` hands it the one `LiveConfigWriter`.
  A `SettingChange` is dispatched as an action (see [Dispatch ordering](#dispatch-ordering)) and
  applied to a copy; config and runtime are stored together and `revision` goes up. A handler does
  not see its own change; the action sent after it and the input queued behind it do.
- A toggle reads the config it is applied to, so two queued toggles cancel out.
- Only a theme can fail, by not existing; `GlobalRuntime::with_theme` looks it up first, and
  on a failure the config stays as it was and the user gets a `UserNotification`.
- The theme switches on the same languages and changes nothing in them. Each grammar capture
  is an interned `ScopeId` (`keydo_core::syntax::scope`) fixed when its queries compile, and each
  `Theme` resolves an id to the style of the nearest scope it defines as it draws, so a highlight
  from any snapshot draws in the current theme's colours.
- Every window is settled after a change. State derived from an earlier snapshot (a diff
  highlighted on a worker) records the `revision` it was derived at and is derived again when it
  is behind.

**Constraints:** a part of the config gets a setting action only if every reader takes it from
the snapshot when it needs it. Anything read once at startup (the leader key, the keymaps built
from it, the editor movement factory) has none; only review enforces this today. Plugins take
their options in their constructors and have no settings.
