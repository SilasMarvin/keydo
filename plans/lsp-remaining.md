# Language server integration — what is left

Companion to `plans/lsp.md`, which is the design. This is the ledger: what shipped, what did
not, and what order the rest should go in. Diagnostics work end to end; everything below is
either a gap that design named and we skipped, or debt the implementation created.

Items are grouped by what unblocks what, not by size.

## Design debt

Two shapes that work but are wrong, and both get harder to change the longer they sit.

### 1. `Courier` — a plugin working around a window-scoped bus

`DispatchBus` carries the window id it was handed out with, and `deliver_event` drops an event
addressed to a window that has closed. A language server outlives any one window, so a bus
captured when the server started stops working the moment that window does — silently, with
every diagnostic after it lost. That was the bug that made diagnostics look permanently broken.

`plugins/keydo_lsp/src/courier.rs` holds the most recent bus in a process-global and every
handler refreshes it with the bus it was called with, which is necessarily live. It works, it
is tested, and it is the wrong place for the fix: `keydo_git` captures `ctx.dispatch()` in its
threads and has the same latent bug, escaping it only because those threads are short-lived.
The third plugin with a background task will write a third courier.

`ClosedBuffer` showed the shape of the real fix. `flush_closed_buffers` (`runner.rs`) dispatches
on the named window when it is alive and any surviving window otherwise, because the event is
about a buffer rather than a window. A buffer-scoped dispatch in core would do that for every
plugin, and the courier would be deleted rather than copied.

**Blocked on:** nothing. **Blocks:** nothing, but it is a correctness hole in `keydo_git` today.

### 2. No request/response correlation

We send exactly one request for the lifetime of a server — `initialize` — and match its reply
against a hardcoded `INITIALIZE_ID`. There is no id allocator, no pending-response table, no
cancellation, and no way to await a reply.

Everything past diagnostics is request/response: hover, goto, completion, formatting, rename,
code actions, inlay hints, signature help. Each one needs the same machinery, so building it
per feature means building it seven times or, more likely, once badly and then copying it.

What it needs: monotonic ids, a map from id to whatever is waiting, `$/cancelRequest` for
superseded work, and a rule for what happens to a pending request when the session ends.

**Blocked on:** nothing. **Blocks:** every feature below.

## Correctness gaps

### 3. No version gate on diagnostics

`plans/lsp.md` is explicit — drop stale responses, do not map them forward — and we do not.
A publish computed against an older document lands at current coordinates. Marks absorb most
of it, but a fast typist sees a diagnostic sitting on the wrong token until the next publish.

The fix is the one the plan describes: stamp requests with `mutation_epoch`, compare on
arrival, drop and leave the outdated flag set so the next idle re-sends.

**Blocked on:** an idle signal, for the re-send half. The drop half stands alone.

### 4. Server capabilities are discarded

The `initialize` result is matched for success and thrown away. Nothing records what a server
can do, so nothing can gate on it. Today that is invisible because diagnostics are pushed
rather than asked for; the first request we send to a server that does not support it will not
be.

**Blocked on:** nothing. **Blocks:** anything that should degrade rather than fail.

### 5. No `shutdown`/`exit`

Servers die by `kill_on_drop` when the daemon exits. rust-analyzer tolerates it. The protocol
asks for `shutdown` then `exit`, and a server with caches to flush will want them.

**Blocked on:** nothing.

## Missing core seams

### 6. An idle signal

Nothing in core drives time (`pending_keys.rs:8` says so). Debounced re-requests need one, and
so does anything that should happen after typing stops. A plugin can own a timer thread and
self-dispatch — the loading panel's spinner does exactly that — but the second plugin to want
it will reimplement it, and the spinner is already the first.

**Blocks:** the re-send half of the version gate, and every on-idle request.

### 7. Inline virtual text with reflow

`DecorationSink` gained inline range highlights for diagnostics. Inlay hints need inline
virtual *text*, which changes where the real text sits. `plans/decorations.md` deliberately
left reflow unexposed for want of a consumer; inlay hints are that consumer.

**Blocks:** inlay hints.

### 8. Plugin config accessor

The plugin reads the merged `languages.toml` itself and owns its schema, which works and keeps
core free of language-server types. `plans/lsp.md` sketched `plugin_config` /
`language_plugin_config` on the loader instead. Nothing needs it yet — the second plugin to
want typed config out of `languages.toml` does.

**Blocked on:** nothing. **Not urgent:** one consumer is not a seam.

## Performance

### 9. `didChange` sends the whole document per keystroke

Incremental sync needs each change in pre-edit line/UTF-16 coordinates, which means emitting
them from the commit path rather than reconstructing after the fact. Fine at current file
sizes; not fine on a large file with a slow server.

## Features not started

In the order they pay off, each one file per `plans/lsp.md`:

| Feature | Also needs |
|---|---|
| hover | correlation table |
| goto definition / references | correlation table |
| gutter signs for diagnostics | nothing — `register_gutter` exists |
| document formatting | correlation table, `PreparedEdit` |
| rename | correlation table, `PreparedEdit`, workspace edits |
| code actions | correlation table, workspace edits |
| completion | correlation table, an idle signal |
| inlay hints | correlation table, inline virtual text, idle signal |
| signature help | correlation table |

Gutter signs are the only one that needs nothing new, and diagnostics are already marks.

## Pull diagnostics

rust-analyzer sends `workspace/diagnostic/refresh` and we answer `-32601`. That is the
pull-diagnostics model — the server saying "ask me again" — and it is the protocol's own answer
to the problem `reannounce_documents` currently solves by closing and reopening every document
when the server goes quiescent.

Implementing `textDocument/diagnostic` would subsume that workaround and handle cases the
workaround does not. It needs the correlation table first, which is why it is not in the
features table: it replaces working behaviour rather than adding any.

## Sequence

1. Buffer-scoped dispatch in core; delete the courier. Unrelated to the rest, fixes `keydo_git`.
2. Correlation table. Unblocks everything.
3. Capability storage, on the back of the handshake work.
4. Gutter signs — small, visible, needs nothing.
5. Hover, then goto. First features on the new machinery.
6. Idle signal, then the version gate.
7. Pull diagnostics, replacing `reannounce_documents`.
8. The rest, in whatever order the editing gets annoying.
