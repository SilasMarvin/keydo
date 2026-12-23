# Architecture

Keydo runs a Rust program assembled by the editor author. The [starter](../crates/keydo_cli/starter/src/main.rs)
and [full example](../example_config/src/main.rs) each choose a movement factory, a
multiplexer, plugins and keymaps. Cargo links those dependencies into the server binary.

## Clients and workspaces

`kdc` selects a workspace from the first file or the current directory and derives a
numeric server ID from its canonical path. An explicit `--server` overrides that choice.
The client connects over a Unix socket, starting `keydo_user_instance` from `PATH` if
necessary. Each client has its own window and callback socket. The server owns the
buffer store, plugin instances and file watcher. The last disconnection shuts it down
even if a buffer has unsaved changes.

The two directions of the RPC protocol are defined in
[`keydo_server_common`](../crates/keydo_server_common/src/lib.rs). The server sends
a full terminal buffer or a diff, cursor information and terminal writes. The client
forwards terminal events. A tool using `--action` with both `--server` and `--window`
connects to an existing server for a single request.

The workspace lockfile keeps the CLI and example on the same dependencies. An
independently built editor resolves its own dependencies. The wire format includes
serialized Ratatui cells and Crossterm events, so incompatible representations can
fail during a session. Check both directions with a separately built editor when
changing these types. Rebuild both binaries and restart the workspace server together.

## Saving files

Every save to a buffer's current path goes through
[`request_save`](../crates/keydo_core/src/buffer/save.rs), which
takes the buffer and an optional `then`: an `AfterSave`, naming an action and the window to run
it in. Save, Save All, the buffer list and Save As to the current path call it. It applies the
whitespace cleanups, takes a snapshot of the resulting revision and queues it on a worker. Once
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
break or joins a bare CR to the next line's LF. Each setting comes from `.editorconfig`
(`trim_trailing_whitespace`, `insert_final_newline`), then the language's `editor.format`, then
`EditorConfig::format`; both are off by default. The bundled Markdown language turns trimming
off, since trailing spaces are hard line breaks, but as with every language setting a project
`.editorconfig` that says `[*] trim_trailing_whitespace = true` overrides it. The buffer reads
its `.editorconfig` when the file is opened, reloaded or saved to a new path; the editor and
language config are read when the save is requested. The cleanup is one revision no window
made, so one undo takes it back and leaves what was typed. Text that needs no cleanup adds no
revision.

With `format.on_save` on (off by default, overridden by the language's `editor.format`, and toggled
with `keydo_core_actions.set_format_on_save`), a save first asks the language's formatter for
the text as it stands and writes nothing until it answers. The formatted text and the cleanups
are one revision no window made, and that revision is what the worker writes, so one undo takes
back both and leaves what was typed. A save that cannot be formatted is still written:

- A formatter that fails, times out (`format.timeout`, 2 seconds) or drops its reply unsent
  gets the cleanups only and a warning; `then` still runs once the write succeeds.
- A formatter that answers `Unavailable` hands over to the next one the language lists; only
  when none is left is the save written with the cleanups, without a warning.
- Text edited while the formatter ran is written as it was when the save was asked for, with
  no cleanup, and the user is told. The edit stays unsaved.
- A buffer that moved to another file meanwhile drops the format; the save fails as any save
  to a moved buffer does.
- A newer save of edited text cancels the pending request and runs both `then`s, in order,
  after its write. A newer save of the same text waits for the pending format instead.
- A save, or a Save As, asked for while a Save As waits for its formatter first writes that
  Save As to its destination, unformatted, and says so; the new save then follows the buffer
  to that path.
- A buffer closed while its save waits is written at once, unformatted, with a warning.
- Reloading the file drops a pending save, and a queued one, with the notification "Not
  saved: <name> was reloaded from disk" and without its `then`, so save-then-quit leaves the
  window open; a pending Save As fails with a notification.
- Shutting down writes every pending save's text as it was asked for, unformatted, and every
  queued save, on the loop before the server stops, and runs no `then`.

A save whose format is abandoned this way, because the text was edited, the buffer closed, a
newer Save As overtook it or the server stopped, writes the snapshot exactly as it was asked
for: no format and no whitespace cleanup, since the buffer may have moved past that text and
no edit made from it can be committed. A formatter that fails or times out abandons nothing:
the buffer is still at that text, so the cleanups apply.

A failed write never runs `then`. A Save As destination opened in another pane while its
formatter runs is not written; the save fails with a notification.

`keydo_core_actions.format_buffer` formats the focused editor's buffer the same way without
saving or cleaning up. The revision records the window's selection as it is when the edit
lands, so undo restores it; a window closed by then records none. It refuses, with a
notification, while a save of the buffer is formatting. A save while it is pending waits for it
and writes its result, whether or not `format.on_save` is on, if the text is unchanged; if the
text was edited, the save cancels it, says so, and writes the text as it stands. A Save As
cancels it with a notification.

Save All sends one notification for the whole set instead of one per file, leaving out buffers
without a file. A formatter has at
most `max_in_flight` requests out at once, four unless it says otherwise; the rest wait their
turn, and a cancelled request gives up its place at once.

Writes to a buffer are serialized. A newer save to the same file replaces a
queued snapshot, even if the newer write fails, and inherits its `then`, which
runs after the newer write. Reloading the file discards any queued snapshot or pending format
and its `then`, as above. Save As finishes a queued save to the original path before writing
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

[`SaveAs`](../plugins/keydo_core_actions/src/save.rs) prompts for a path or accepts
one as an argument. Relative paths start in the file's directory, or the working
directory for a scratch buffer. Saving to the current path is a plain save. Once
confirmed, Save As to a new path runs synchronously on the editor loop. It writes
the text cleaned up as the destination's `.editorconfig`, language and the editor
ask for, and applies that cleanup to the buffer only once the write succeeds. When
the destination's language has a formatter and formats on save, the prompt closes
and the write waits for the formatter's answer; the buffer takes the new path, the
format and the cleanup only once that write succeeds, and a failure is a
notification.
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

## Registration

The [builder](../crates/keydo/src/builder.rs) assembles an editor in stages.

1. `Keydo::builder` sets the leader key and registers linked widget and attachment
   actions. The [registration macros](../crates/keydo_core/src/action/macros.rs)
   submit handlers to `inventory` at link time.
2. `add_plugin` rejects duplicate plugin types. It registers that plugin’s actions
   before calling `Plugin::setup` with a registrar. Setup can install keymaps,
   listeners and rendering providers.
3. `build` checks mode IDs, action ownership and keymaps and constructs the action
   search index. The typed builder also requires every plugin named in
   `Plugin::Requires` at compile time. Calling `unchecked()` moves that requirement
   to runtime so a configuration can add plugins conditionally.

Themes, languages and other named definitions live in a
[`Catalog`](../crates/keydo_core/src/catalog.rs) per type, which starts with what Keydo
bundles. Plugins edit catalogs in `setup` and the editor's `main` edits them on the
builder, both through `catalog_mut`, in program order. `build` validates every catalog
and freezes them into the `GlobalRuntime`, so a plugin reads them from the runtime
rather than in `setup`. `keydo_core` defines the themes and languages; `keydo_lsp`
defines the servers, and a language refers to them by name. Core never reads those names.

A plugin registers a formatter by name with `registrar.register_formatter(name, handler)`,
whose name may be built at runtime. The registration chains `.default_for(|language| ..)` to make
it a default, `.max_in_flight(n)`, and `.on_cancel(|plugin, id, ctx| ..)`, which runs on the
main loop with the `FormatRequest::id` of a request that timed out or was replaced, for a
formatter whose work lives in its own state; one whose work runs in a task awaits
`FormatReply::cancelled()` instead. A language's `formatters`
names the ones to try, in order: `None` takes the defaults, in registration order, and
`Some(vec![])` turns formatting off. `build` fails on a name no plugin registers and on a
name registered twice. The handler receives a `FormatRequest` and answers through its
`FormatReply`, from any task; the request is a hidden global event the runner sends once the
batch's edits are announced, so the formatter has seen every edit to the text it gets. A plugin
tests its formatter with `keydo_core::test::formatter`, which hands it a request built from a
`Stage`'s buffer and captures the reply.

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
[pending key state machine](../crates/keydo_core/src/window/pending_keys.rs).

A matched binding can run an inline function or invoke a registered action.
`WidgetDispatch` can target the focused widget, the main widget, the most recent
matching focus entry, or a specific widget or attachment. Dispatch checks that
the target still exists and can handle the action in its current mode.

## Dispatch ordering

Everything reaches the server's main loop as a message on one channel: keys and other terminal
input, `kdc --action` requests, what the file watcher finds, and what code sends with
`DispatchBus`. Code that handles one message often sends more: picking a completion sends the
edit, `j k` sends leaving insert mode and then a save, an edit sends `BufferEdited`.

What the bus sends is one of two kinds, and the kind decides the order. An **event** reports what
has happened (`BufferEdited`, `BufferSaved`; a redraw is ordered as one). An **action** asks for
something to be done: an action for a window, a server action, a setting change.

**Guarantees** (enforced in `ServerRunner::run_batch` and `RunnerDispatchSink`), for what code on
the loop sends — a handler, a settle, a widget's `Drop`, the runner announcing edits:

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
- Nothing chooses between the two: where the sending code runs decides. The runner's task holds a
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
`keydo_core_actions::settings`: `SetTheme` takes a theme name, `SetSoftWrap` a `Switch` (`on`,
`off` or `toggle`), `SetScrolloff` a `u16`, and so on. A binding names the action and its typed
params:

```rust
layer.bind::<EditorNormal>().action_with::<SetSoftWrap>(Switch::Toggle).keys("Leader w");
```

From the palette or `kdc --action` the same action reads its params as typed:
`keydo_core_actions.set_soft_wrap toggle`.

Each is an ordinary plugin action that is also a `keydo_core::settings::SettingAction`, whose
`apply(params, &mut GlobalConfig) -> bool` makes its change. Running it sends a `SettingChange`
with `DispatchBus::configure`, which is the one way to change the config; code outside a handler
(the theme picker previewing a theme) sends `SettingChange::new::<SetTheme>(name)` the same way.

The config and the runtime built for it live in a `keydo_core::live_config::LiveConfig`, an
`ArcSwap` of a `ConfigSnapshot { config, runtime, revision }`.

**Guarantees** (enforced in `ServerRunner::configure` and `LiveConfig`):

- Nothing stores a config or a runtime. A handler context and a frame each load one
  `ConfigSnapshot` when they start, and `ctx.config()` / `ctx.runtime()` read it, so each sees
  one consistent config throughout. Anything that reads later (a preview worker) clones
  `ctx.live_config()` and loads it each time it needs one.
- Only the runner changes the config: `LiveConfig::new` hands it the one `LiveConfigWriter`. A
  `SettingChange` is dispatched as an action (see [Dispatch ordering](#dispatch-ordering)) and
  applied to a copy; config and runtime are stored together and `revision` goes up. A handler
  does not see its own change; the action sent after it and the input queued behind it do.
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
