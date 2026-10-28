1. Closed: no longer happens. In a 40-column pane, typing past the right edge one key at a time or in a burst, and moving out and back with `l` and `h`, keeps the cursor on the cell its column says

2. Clearly define keydo invariants that are required to be followed by AI Agents -- what does a good change in keydo's repo look like -- what does a bad change look like

3. Closed: no longer happens. A mode change is a window op applied as soon as the action that queued it returns (`dispatch_invocation`), so the next key in the same batch is classified under the new mode. Fast `ij`, `i5` and `jaQjk` all behave. Anything the next key depends on must be a window op, never something sent over the dispatch bus

4. Allow for inline actions to have valid registry metadata so they can be discoverable via search, etc...

5. Evaluate range, selection, etc... that we took in from Helix -- what do we want to leave, what do we want to remove. Do we want things like `ensure_invariants`?

6. Evaluate methods taken from helix, what is unused and should be booted. 

7. Move some items not directly related to search out of the search plugin and into helix movement plugin (or wherver they belong) if they exist there otherwise remove -- we don't need new fancy search things

8. Reorganize the window module and make sure things are in appropriate files

9. CRITICAL: Decide if we need to remove the ExecutionContext trait and just have the ExecutionContext be a struct

10. Refactor module structure to eliminate module_inception patterns in:
    - `crates/keydo_core/src/tui/widget/editor/` (rename `editor.rs` to avoid `editor::editor` nesting)
    - `crates/keydo_core/src/window/` (rename `window.rs` to avoid `window::window` nesting)
    This is a style/naming issue (code works fine), but idiomatic Rust avoids this redundant nesting

11. Reduce error type size by boxing large error variants:
    - `keydo_loader::config::ConfigError` (160+ bytes)
    - `keydo_loader::grammar::tools::GrammarToolsError` (160+ bytes)
    - `keydo_core::runtime::GlobalRuntimeError` (160+ bytes)
    - `keydo_core::theme::ThemeManagerError` (160+ bytes)
    Current impact: 31 clippy warnings, reduces stack usage and API clarity

12. Create type aliases for complex trait object types in:
    - `keymap.rs` (Arc<dyn Fn(...) -> ...> patterns)
    - `plugin/registrar.rs` (HashMap with complex listener types)
    - `action/registry.rs` (Arc<dyn Fn(...)> patterns)
    This improves readability and maintainability (10 clippy warnings)

13. Virtual-line blocks taller than about two screens can't be fully shown -- the cursor must stay on screen on a text row, so a view shows at most `height - 1 - scrolloff` rows of a block from the line above it and as many from the line below, and the middle of a taller block (a large git deletion with the inline diff on) is never drawn. A block after the last line is worse: `softwrapped_dimensions` and the end-of-document clamp don't count its rows, and even counted only `height - 1 - scrolloff` of them are reachable. Helix has the same limit and sidesteps it by capping its one provider (inline diagnostics). Candidate fix: cap each block when `ViewLayout` is lowered to the rows the last frame's height and scrolloff can reach, ending it with a themed "N more lines" row -- core is the only place that knows the viewport, so a provider can't cap correctly itself

14. Closed: opening a file shows the buffer already holding it (`BufferStore::holding_file`, symlinks resolved, previews and partial loads skipped), so two windows on one file share one buffer and one server document. A jump within the file already shown moves its editor instead of reading the file afresh, which used to drop its unsaved edits

15. Fold what every floating picker reimplements into `keydo_picker`:
    - `spawn_float` -- "build a `kdc --action` command, add the server and origin window, run it in a pane" -- is written out in seven plugins, and `mount` -- "make the widget, focus it, subscribe to `PickerRefresh`" -- in three. Moving them touches five plugins, which is why it is its own change
    - The file preview reads from disk, so a modified open file previews stale text at the right line number. `keydo_lsp`, `keydo_file_search` and the git pickers all have it
    - `ColumnSpec::header` is never rendered. Every picker passes column headers and no picker shows them

16. Whether an event reaches one window or every window is invisible in the typing -- `on::<E>()` reads the same for both and the handler signature is identical. Only `KeydoEvent::addressed_to` decides, and 31 of the 32 events in the tree take the `None` default. A plugin handler can tell at runtime, since an unaddressed event runs it once with no window; a widget cannot, because an unaddressed event is dispatched once per window and `ctx.window_id()` is its own window either way. `PickerRefresh` carries an empty payload, so every picker widget in every window wakes on any picker's refresh with nothing to filter on

17. Plugins cannot build an `ExecutionContext` or a `ViewContext`, so no plugin can test a decision made inside a widget. `keydo_core::test::runtime` is `#[cfg(test)] pub(crate)` (`crates/keydo_core/src/test.rs:186`), doubly unreachable from outside the crate, and `GlobalRuntime::new` reads the developer's own `~/.config/keydo/languages.toml` and theme from disk, so a plugin cannot stand one up by hand either. The workaround people reached for is to extract the decision into a free predicate and unit-test that, leaving the `if` that consults it bare: `ui::loading` pins `shows(bool, usize)` while hardcoding its argument to `true` paints the loading panel over pickers and every non-editor window; `hover::still_describes` is pinned while neutering the `if` in `HoverPanel::settle` means the panel never closes again; `format`'s wire options were only testable once lifted out into `options_of`. Three independent audits found the same shape in three unrelated files and each time the call site survived mutation with the whole suite green. The fix is upstream of all of them -- expose `test::runtime::env` to plugins behind a feature and let the call sites be driven directly, then revisit whether the extractions still earn their place

18. A control character in a buffer takes a column and draws nothing. `grapheme_width` gives every character a width of at least one on purpose -- the comment says control characters are "textual elements that can be edited" -- but the text goes out through `set_string`, and ratatui's `set_stringn` drops any grapheme containing one: `.filter(|symbol| !symbol.contains(char::is_control))`. So keydo reserves the cell, ratatui never writes it, and each frame starts from a buffer `swap_buffers` has reset, leaving a blank column the cursor can sit on and movement steps over. Nothing in `keydo_core` substitutes `^K`, U+2400 or U+FFFD. This is how every C0 character has always rendered; narrowing the line-break set only added VT, FF and NEL to the set of characters that reach it, since those used to be line breaks and never rendered as text. U+2028 and U+2029 are `Zl`/`Zp` rather than control, so they pass the filter and reach the terminal verbatim

19. `append_line_range_segment` (`crates/keydo_core/src/buffer/core.rs:688`) counts lines with `memchr_iter(b'\n', ..)`, so the partial-load path breaks only on LF while the rope also breaks on CR and CRLF. The number it produces feeds `line_number_offset()` and from there the gutter, so a bare-CR file loaded in pieces numbers its lines differently from the same file loaded whole. Older than the line-break work and narrowed rather than widened by it

20. `auto_detect_line_ending` can return `CR`, which becomes the buffer's line ending, which is what Enter inserts (`input.rs:94`) and what open-line-above and below insert (`builtin_movements.rs:841-866`). Open a file that uses bare carriage returns and every line typed into it is a bare carriage return, so the file ends up mixed. Nothing rewrites what is already there -- a save writes the rope through verbatim -- so this is only about what new text gets. The function already skips VT, FF and PS; the question is whether classic-Mac output is worth keeping now that it is the only exotic ending left

21. Nothing tells a plugin the cursor moved. A widget's settle runs after every unit of work and can see the selection, which is how hover and the completion list close when the cursor leaves what they describe; what is missing is a way to re-ask the server on a move, which the signature panel needs because only the server knows where a call ends (LSP-WORKLIST 20). Both editors solve this with an event: Helix registers `SelectionDidChange` and re-asks the server, VS Code registers `onDidChangeCursorSelection` and does the same, and in both the panel closes because the server answers "not in a call" rather than because the editor worked out where the call ended. A selection-changed event would let keydo do the same

22. Snippets, as a core feature. rust-analyzer sends call arguments (`init_logging(${1:mode})$0`) only to a client that claims `completionItem.snippetSupport`, and its assists use snippet text edits too; keydo claims neither, so accepting a function inserts the bare name, and `completion::filled_in` flattens any snippet a server sends anyway. What it takes: a parser for the LSP snippet grammar (tabstops, placeholders, choices, variables, nesting); tabstops held as marks so they move with edits, and mirrored tabstops as multiple cursors; a session that is an overlay on the editor in insert mode, binding Tab and Shift+Tab to move between tabstops and ending when insert does; and an entry point for inserting a snippet as an edit. Completion's side is LSP-WORKLIST 22. Its own PR

23. No panic isolation on the runner task: a panic in any handler, provider or widget unwinds it and the editor freezes silently. Each language server's session task is guarded; the runner that drives every plugin is not. `catch_unwind` around a unit of work, reporting the panic and dropping what it was doing, would keep the editor alive

24. An edit made during the end-of-message settle loop is not announced until the next message arrives. `flush_buffer_events` runs after each message is handled, but the settles that follow (`written_to` in `ServerRunner::run`) can edit a buffer too, and those edits wait in `unannounced` until something else wakes the runner. Plugins hear nothing in the meantime: a language server gets no `didChange` while the editor sits idle. Other windows showing the buffer are already moved through the edit before they are drawn, so only the `EditedBuffer` event is late. The fix is to flush again once the settle loop ends, and to repeat while that flush queues more work

25. A buffer stays open until `BufferStore::remove` removes it, and `Buffer::is_modified` says whether its text differs from what was last loaded or saved. `keydo_buffer_list` lists the open buffers, marks the modified ones, and opens, saves and closes them, refusing to close one with unsaved changes unless forced. What is left: nothing stops the server from exiting with unsaved changes, and the status line does not mark a modified buffer

26. Closed: each revision in a buffer's history keeps the selection of the window that made it, from before and after the edit, and undo and redo hand it back. The editor restores it when it is in that window and maps its own selection through the change otherwise, so a jump that builds a new editor no longer loses where undo puts the cursor

27. A buffer kept open while no window shows it is never reloaded, so a file changed on disk meanwhile (a `git checkout`, a formatter run from a shell) shows its old text when it is opened again. Saving it is refused by the mtime check in `tui/widget/document/save.rs`, so nothing is lost, but the view is stale until it is refreshed
