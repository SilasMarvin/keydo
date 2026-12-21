# keydo_lean

> **Work in progress.** Expect rough edges and breaking changes.

Lean 4 support beyond what the language server protocol gives, through `keydo_lsp`:

- A goals sidebar docked right of each window showing a `.lean` file, with the goals and expected type at the cursor. `keydo_lean.toggle_goals` hides or shows it for the session; `LeanPlugin::auto_open(false)` starts it hidden.
- A gutter bar marking the lines Lean is still checking, and where checking stopped.
- `keydo_lean.restart_file [current|all]`, Lean's "Restart File", for when imports are out of date.

It needs `LspPlugin` and the `lean` server from `languages.toml` (`lake serve`):

```rust
let builder = builder
    .add_plugin(LspPlugin::new())?
    .add_plugin(LeanPlugin::new())?;
```

For `\alpha`-style unicode input, add `keydo_unicode_input`.
