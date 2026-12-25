# Contributing to Keydo

Install [mise](https://mise.jdx.dev/) and Rust with nightly rustfmt. From the
repository root, run these checks before opening a pull request.

```sh
mise format
mise run //:check
mise test
mise clippy
```

Tests that need a Tree-sitter grammar skip when it isn't built. Once `kdc --install`,
`kdc --grammar --fetch` and `kdc --grammar --build` have built the bundled grammars, run
`KEYDO_REQUIRE_GRAMMARS=1 mise test` so those tests fail instead of skipping.

Run `cargo test -p keydo_lsp` to test just the language server plugin.

## Running your changes

Install the client and the [example editor](example_config/src/main.rs) from the checkout.

```sh
cargo install --locked --path crates/keydo_cli
kdc --install --config example_config
```

This replaces the `kdc` and `keydo_user_instance` you have installed. Close every client in a
workspace to start its server from the new build. To go back to your own editor, run
`cargo install --locked keydo_cli` and `kdc --install --config ~/.config/keydo`.

## Workspace

- `crates/` contains the editor, client and shared libraries.
- `plugins/` contains optional workspace members. Add a plugin to an editor’s
  dependencies and register it in the editor. The check task builds each plugin
  separately to catch missing dependencies or features.
- `example_config/` is the full example editor. The [starter](crates/keydo_cli/starter/)
  is a standalone project. The mise tasks test both against the checkout.

Bundled languages are defined in [bundled](crates/keydo_core/src/syntax/config/bundled/) by first letter,
with their [queries](crates/keydo_core/queries/) beside the crate’s source, and
[themes](crates/keydo_core/src/theme/) are Rust modules. Bundled language servers are in
[keydo_lsp](plugins/keydo_lsp/src/config/bundled.rs). Add the license notice of anything adapted.

## Writing code

Follow the [development principles](docs/development-principles.md) and the
[guide to code comments](docs/code-comments.md). Challenge assumptions that would make the plugin
API harder to maintain.

- Write consistent, defensive Rust. `mise format` applies `rustfmt.toml`.
- Keep modules small. Shared helpers go in `keydo_stdx` or `keydo_server_common`.
- A module with submodules lives in `name/mod.rs`, never `name.rs` beside `name/`. Clippy's
  `self_named_module_files` lint enforces this.
- Log with `tracing`, not `println!`.
- Import items with `use` instead of writing long paths. If two names collide, write the full path
  for one.
- Avoid `pub use` re-exports, so each item has one path. Flattening a private module into its parent
  is fine.
- Finish what you start. Leave no placeholders, and no TODO without an agreed issue.

### Public API

- A 0.x crate's types may appear in a public signature only when Keydo cannot sensibly own the
  type. Plugins then reach it through `keydo_core::plugin::deps`.
- `__private` exists only for what macro expansions in other crates must name, and is outside
  semver. It is the one `#[doc(hidden)]` item. Make anything else `pub(crate)`, a `test-support`
  helper, documented API, or `pub` in a private module when a public bound, a sealed trait or a
  macro expansion must name it.
- Mark `#[non_exhaustive]` on public structs that Keydo builds and plugins only read, and on public
  enums that may grow, errors included. Give them a constructor when another crate must build one.
  Enums the engine must handle in full, which plugins only build, stay exhaustive.
- The workspace `rust-version` is the minimum supported Rust. Raise it deliberately, never as a side
  effect.

### Errors

- An error's `Display` is a capitalised phrase that never includes its source. Keep the cause as
  the error's `source`.
- An error for a failed operation reads "Could not <operation>", such as "Could not save
  {path}".
- A leaf error that names a condition states it plainly, such as "The buffer has no file path" or
  "Git is not available".
- Never begin a message with "Failed", "Unable", "Cannot" or "Error".
- Each layer of a chain adds only what its parent does not say. A wrapper names the operation and
  its subject, as in "Could not save \"/p\"". The cause under it states why, without repeating
  the operation or the subject, as in "The file is read only" or "Permission denied".
- A cause that can reach a person on its own must read sensibly alone. Wrap it only where it
  reaches a person through a wrapper.
- Name the path the operation acted on, such as a symlink's resolved target.
- Where an error reaches a person, in a notification, a log, a client reply or `main`, print it
  with `keydo_stdx::error::with_causes`, which shows each cause once.

### Tests

Put a module's unit tests in their own file: `#[cfg(test)] mod tests;` in `name/mod.rs`, `lib.rs`
or `main.rs`, with the tests in `tests.rs` beside it. When they outgrow one file, make it
`tests/mod.rs` and give each group its own file beside it. `mise run //:check` rejects a test module
written inline. Include focused tests with each feature. Keep them deterministic: seed random
numbers and do not sleep on the clock.

## Pull requests

Write short, imperative commit summaries, such as `Fix server timeout`, and add a body when the
reason is not obvious. Keep diffs small and organized by crate. Describe the scope, the effect on
users and the testing, name any `plugins/` changes, and link issues.

## Upgrading grammars

Each language's definition pins its grammar to a repository and a commit. Move the pins to the
latest upstream commits with

```sh
mise run grammars upgrade rust python
```

Name no languages to try every one. A pin moves only if the grammar builds and the queries of every
language using it compile. The rest keep their commit, and the reason is printed. The first run
over every grammar needs about 2 GB under `target/grammars`.

A query that compiles can still miss new syntax or color it wrongly, so read the linked upstream
changes and look at a file in the language. When a query fails, fix it in
[queries](crates/keydo_core/queries/), set the new commit and run `mise run grammars check NAME`.
CI runs the check over every grammar when these files change.

## Packaging

For packaging changes, run `mise run publish --dry-run`. It packages and builds every crate
without uploading.

## Releasing

Every crate shares one version. To release:

1. Change it in the workspace `Cargo.toml`, for the package and each Keydo dependency, and in the
   [starter's manifest](crates/keydo_cli/starter/Cargo.toml.in).
2. Run `cargo update --workspace` and merge.
3. Push a tag of that version on `main`, such as `v0.1.0`.

The release workflow publishes every crate with the
`CARGO_REGISTRY_TOKEN` repository secret, a crates.io token that can publish new crates and updates.

crates.io takes five new crates at once and then one every ten minutes. The workflow waits as
needed, and rerunning it publishes only what is missing. `mise run publish` does the same locally.
