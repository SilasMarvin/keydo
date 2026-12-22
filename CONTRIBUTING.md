# Contributing to Keydo

The Cargo workspace includes the editor and client in `crates/`, optional plugins
in `plugins/` and the full editor in `example_config/`. The example is private to
the workspace. A plugin becomes part of an editor through its Cargo dependencies
and configuration. Workspace membership alone does not enable it.

## Local development

Use [mise](https://mise.jdx.dev/) and Rust with the nightly formatter. From the
repository root, run

```sh
mise run //:check
mise test
mise clippy
mise run //:format -- --check
```

Use `mise format` to write formatting changes. For a focused run, use a package
name, for example `cargo test -p keydo_lsp`. To install both binaries and open a
file with the example, run `mise run //:run-local -- example_config -- README.md`.
This replaces the installed client and editor.

## Adding a plugin

Create a library under `plugins/`. Inherit the workspace package metadata and use
workspace dependencies for shared crates. Give the crate a description and keep
its name consistent with the directory. When another crate depends on it, add a
path and version under `[workspace.dependencies]`.

A single lockfile keeps the client and example on the same RPC dependencies.
Cargo combines dependency features across selected packages. A full build can
therefore expose `keydo_core/runner` or `test-support` to plugins that would fail
in a smaller editor. The check task compiles each plugin library separately.
Keep `test-support` in dev-dependencies and leave `runner` to the editor.

The starter is a separate Cargo project embedded in `keydo_cli`. Its manifest
is stored as [Cargo.toml.in](crates/keydo_cli/starter/Cargo.toml.in) so Cargo
includes it in the client package. The mise tasks build a temporary copy with
local patches. Keep its Keydo versions aligned with the workspace. Run the
starter and example tests after changing plugin registration or keybindings.

## Bundled assets

Add themes under `crates/keydo_loader/runtime/themes/<name>.toml` and queries
under `crates/keydo_loader/runtime/queries/<language>/*.scm`. Include upstream
license notices alongside the files. The loader builds a sorted index from
these directories and embeds the text without compression. Rebuild the editor
to change its defaults. For local iteration, point `KEYDO_RUNTIME` at the
runtime directory and check the search order with `kdc --runtime`.

## Checking release artifacts

From a clean tree, check the locked dependency graph against RustSec and build
the distributable archives without publishing.

```sh
mise exec cargo-deny@0.22.3 -- cargo deny --workspace --locked --all-features check advisories sources
cargo package --locked --workspace --exclude keydo_user_instance
```

Check that the CLI archive contains the starter and the loader archive contains
the languages, themes, license and query files. A release needs the library and
plugin dependencies available before users can build the starter with
`kdc --setup`. Test that flow with an isolated home directory and Cargo install
root to avoid replacing an existing editor. The shared README uses links from the
repository root so they work on both GitHub and the two crates.io package pages.

## First release

Run `cargo publish --dry-run --locked --workspace --exclude keydo_user_instance`
to verify packaging and dependency order without uploading. Check the
[crates.io rate limits](https://crates.io/docs/rate-limits) before scheduling a
release with many new names. The dry run does not reserve names or publishing quota.

Publish the starter’s dependencies before `keydo_cli`. Cargo cannot infer this
constraint from the starter’s embedded manifest. Each group below depends only on
previous groups of Keydo crates.

1. `keydo_stdx`
2. `keydo_loader`
3. `keydo_core`
4. `keydo_clipboard`, `keydo_multiplexer`, `keydo_notification_toast`, `keydo_picker`,
   `keydo_server_common`, `keydo_snippet`
5. `keydo`, `keydo_jump_list`
6. `keydo_core_actions`, `keydo_flash`
7. `keydo_file_search`, `keydo_live_grep`, `keydo_lsp`
8. `keydo_helix_movement`
9. `keydo_cli`

The remaining 11 plugins can follow separately. Publish `keydo_status_line` before
`keydo_git`. After publishing, verify the install commands in the README and
remove the pre-release wording.

See [development principles](docs/development-principles.md) and
[code comments](docs/code-comments.md) for review conventions.
