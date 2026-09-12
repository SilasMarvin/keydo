# Language server integration — plan

Goal: language server support as a plugin, with core gaining only generic seams.

## It is a plugin

Everything a language server client needs is already in the plugin API except the seams listed
below, and none of those is LSP-shaped.

| Need | Existing mechanism |
|---|---|
| long-lived server processes | plugin-owned state; handlers run inside tokio (`example_config/src/main.rs:53`) |
| async result → main loop | `DispatchBus::dispatch_event` from any thread (`keydo_git/src/lib.rs:262`) |
| per-buffer state, in-flight coalescing | `Extensions`, plus the `in_flight`/`dirty` idiom |
| position tracking across edits | marks (`plans/marktree.md`) |
| applying server-computed edits | `EditorView::prepare` → `PreparedEdit` → `apply_prepared_edit` |
| gutter signs, keybinds, actions | `register_gutter`, `keymaps_mut`, `register_action` |
| workspace root | `ctx.workspace()` |

`PreparedEdit` deserves the callout: it stamps a transaction with the revision and epoch it was
planned against and refuses to apply if the buffer moved. That is exactly what a rename or format
response needs, and it already exists.

**The boundary:** no LSP types in `keydo_core`, no protocol awareness, no `Diagnostic` type. The
marks payload is the plugin's own.

Tree-sitter is core and LSP is not, because the render loop synchronously depends on tree-sitter
(`highlight_lines` runs every frame) and depends on no language server. LSP data reaches the
screen through the decoration seam, which is generic.

## Core changes required

**`ClosedBuffer` event.** `BufferStore::remove` (`store.rs:55`) fires nothing, so there is no
`didClose`, the server keeps analysing files that are gone, and per-buffer plugin state leaks.
`keydo_git` leaks the same way today.

**An idle signal.** Nothing in core drives time — `pending_keys.rs:8` says so. Debounced
re-requests need one. A plugin can own a timer thread and self-dispatch, so this is not strictly
blocking, but the second plugin to want it will reimplement it.

**`DecorationSink` inline primitives.** It emits `line_highlight` (whole-line background) and
`virtual_lines` (a block after a line). Diagnostics need an inline *range* style; inlay hints need
inline virtual *text*, which reflows. `plans/decorations.md` deliberately left reflow unexposed
for want of a consumer — inlay hints are that consumer.

**Plugin config access.** See below.

Plugin health checks (`plans/health-checks.md`) are a prerequisite for reporting server status
from `kdc --health`, but not for the plugin working.

## Configuration

Servers are configured in `runtime/languages.toml`, and core gains no language-server type.

Two facts make this cheap. Serde ignores unknown fields and `LanguageConfiguration`
(`syntax/config.rs:21`) has no `deny_unknown_fields`, so the key already parses and is discarded.
And merging happens at the `toml::Value` level before deserialization
(`keydo_loader/src/config.rs:38`), so user overrides of plugin keys already merge correctly.

The shape must cover two levels, because one server serves several languages:

```toml
[[language]]
name = "rust"
language-servers = ["rust-analyzer"]

[language-server.rust-analyzer]
command = "rust-analyzer"
```

The loader already builds the merged `toml::Value` on the way to deserializing. Retain it and
hand out typed slices of it, rather than adding `#[serde(flatten)]` maps to the typed structs:

```rust
impl LanguageLoader {
    pub fn plugin_config<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, ConfigError>;
    pub fn language_plugin_config<T: DeserializeOwned>(
        &self,
        language: &str,
        key: &str,
    ) -> Result<Option<T>, ConfigError>;
}
```

Core neither reads nor validates these; the plugin owns the schema and the error messages. This
is `Extensions` — type-keyed plugin state at the scope that owns its lifetime — applied to config.
A debug-adapter or formatter plugin will want the same seam, which is why it is not a
`language_server` field.

## Crates

Split on "does this know about keydo".

**`plugins/keydo_lsp_client/`** — no keydo dependency. `tokio`, `serde`, `serde_json`,
`lsp-types`. Speaks pure LSP types and leaves coordinate conversion to the caller, which is what
keeps the boundary clean. Testable against a fake server subprocess with no editor.

- `transport.rs` — Content-Length framing, read/write tasks, stderr drain to `tracing`
- `jsonrpc.rs` — envelopes, id allocation, the pending-response correlation table
- `client.rs` — spawn, `initialize` handshake, capability storage and gating, typed
  request/notify methods, `shutdown`/`exit`
- `lib.rs` — errors, capability accessors

**`plugins/keydo_lsp/`** — the plugin.

- `lib.rs` — `LspPlugin`, `setup()` wiring events, actions, decoration and gutter registration
- `registry.rs` — one server per (workspace root, language), start on demand, stop on last close,
  restart on crash, buffer→server mapping
- `position.rs` — `Position { line, utf-16 col }` ↔ char offset with encoding negotiation. Pure
  and heavily tested; this is where silent corruption lives
- `sync.rs` — `didOpen`/`didChange`/`didClose`, version stamped from `mutation_epoch`
- `diagnostics.rs` — `publishDiagnostics` → marks, with the version gate
- `decoration.rs`, `gutter.rs` — drawing from the marks
- `config.rs` — server config
- one file per feature as each lands: `hover.rs`, `goto.rs`, `inlay_hints.rs`, `completion.rs`,
  `format.rs`, `rename.rs`, `code_action.rs`

Use `lsp-types` directly, no fork. Helix forked at 0.95.1 because `url::Url` implements the WHATWG
spec while LSP requires RFC 3986, so URIs did not round-trip byte-for-byte; upstream 0.97 replaced
it with a newtype over `fluent_uri::Uri<String>` serialized via `as_str()`. If a server ever fails
to match a URI we sent it, that is the first place to look.

`serde_json`, not `sonic-rs`. Helix uses the latter at exactly one site — deserializing incoming
messages — and it wants `-C target-cpu=native` to reach its SIMD paths, which conflicts with a
portable binary. The swap is near-mechanical if semantic tokens or completion ever profile hot.

## Staleness: drop, do not map

Both Neovim and Helix drop or ignore stale responses rather than mapping them forward. Neovim is
explicit — `inlay_hint.lua:159` compares `util.buf_versions[bufnr] ~= ctx.version` and returns —
and it has a marktree it could have used for this and chose not to. Helix does no version check at
all and lands stale responses at current coordinates, which is a bug it absorbs by re-requesting
on idle.

So: no changelog, no retained document snapshots, no reference-counted edit handles. The loop is

1. an edit drags existing marks along and flags the provider outdated,
2. idle sends a request stamped with the current `mutation_epoch`,
3. the response is applied only if the epoch still matches; otherwise it is dropped with the
   outdated flag left set, so the next idle re-sends.

Neovim additionally cancels superseded in-flight requests and refuses to send a second request for
a version already requested. Both worth copying.

Helix clears its outdated flag when a response lands, even a stale one, so a response arriving
after an edit leaves wrong hints with nothing scheduled to fix them. Do not copy that.

## Sequencing

1. `keydo_lsp_client`: transport and jsonrpc, tested against a fake server.
2. `client.rs`: `initialize`/`initialized`/`shutdown`, capability gating.
3. `keydo_lsp`: plugin scaffold, `position.rs` with tests, config loading.
4. `sync.rs` with full-document sync. Incremental `didChange` later — it needs each change in
   pre-edit line/utf-16 coordinates, which means emitting from the commit path.
5. `diagnostics.rs` → marks, with the version gate.
6. `DecorationSink` inline range highlights, then `decoration.rs` and `gutter.rs`. First thing
   visible on screen.
7. Everything else, one feature per file, independently testable.
