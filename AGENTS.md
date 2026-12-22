# Working on Keydo

Keydo is an early-stage modal terminal editor. Write consistent, defensive Rust and follow
the [development principles](docs/development-principles.md). Challenge assumptions that
would make the plugin API harder to maintain.

## Project structure

- `crates/`, `plugins/` and `example_config/` share the root Cargo workspace and lockfile.
- The starter under `crates/keydo_cli/starter/` becomes a standalone user project at setup.
- Bundled languages (`syntax/config/bundled/`), queries (`queries/`) and themes (`theme/`) are in `crates/keydo_core/`; bundled language servers are in `plugins/keydo_lsp/src/config/bundled.rs`.
- Read [Contributing](CONTRIBUTING.md) for the development and release checks.

## Build, Test, and Development Commands
- Always use `mise run //:check` for compile validation. It checks the workspace, each plugin library in isolation and the starter. Treat it as the single source of truth for “does it compile?”.
- `mise format` and `cargo clippy --all-targets --all-features` keep formatting and linting consistent; run before sending changes.
- `mise clean` cleans the shared target directory.
- `mise test` runs all tests for the workspace, configs and plugins
- `mise tasks --all` lists available mise tasks across the repo.

## Coding Style & Naming Conventions
- Rust 2024 edition with 4-space indentation; prefer `tracing` over `println!`.
- Follow `rustfmt.toml` (100-column width, wrapped comments, item-level import grouping).
- Keep module boundaries small; consolidate shared helpers in `keydo_stdx` or `keydo_server_common`.
- Code comments are not free! Review @docs/code-comments.md before adding comments

## Testing Guidelines
- Co-locate unit tests with the module using `#[cfg(test)] mod tests;`; for async code, use `#[tokio::test]`.
- Favor deterministic tests with seeded RNGs (`rand`) and avoid wall-clock sleeps.
- When adding features, include focused tests in the affected crate and run `cargo test -p <crate>` plus relevant `mise run` tasks (e.g., `mise run //:format -- --check`).
- Before reporting changes as successful, always run `mise run //:check` to ensure the workspace, example_config, all plugins and the starter pass `cargo check`.

## Commit & Pull Request Guidelines
- Use short, imperative summaries (`Add CLI subcommand`, `Fix server timeout`). Add bodies for rationale when non-trivial.
- Pull requests should describe scope, user impact, and testing performed. Link issues when applicable and attach CLI/terminal snippets if behavior changed.
- Keep diffs small and organized by crate; mention any `plugins/` changes explicitly.

## Best Practices
- Do not leave TODOs unless they were explicitly agreed and tracked; otherwise finish the work or open an issue.
- Avoid half-baked or placeholder implementations; ship complete slices or keep changes behind flags.
- Remove refactor-only comments or notes that will confuse readers; keep comments actionable and current.
- Avoid `pub use` re-exports; prefer explicit imports to keep APIs obvious. Flattening a private module's items into its parent is the exception: each item keeps one path.
- Prefer local `use` imports instead of long fully-qualified paths; if a naming collision exists, use the full path for the conflicting item to keep code readable.

## Public API Rules
- A 0.x crate's types may appear in a public signature only when keydo cannot sensibly own the type; plugins then reach it through `keydo_core::plugin::deps`.
- `__private` modules and `#[doc(hidden)]` items exist for macros and the runner; they are outside semver.
- Mark public structs that keydo builds and plugins only read, and public enums that may grow (errors included), `#[non_exhaustive]`; give them a constructor when another crate must build one. Enums the runner must handle in full, which plugins only build, stay exhaustive.
- The workspace `rust-version` is the MSRV; raise it deliberately, never as a side effect.

