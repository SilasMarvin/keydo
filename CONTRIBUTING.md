# Contributing to Keydo

Install [mise](https://mise.jdx.dev/) and Rust with nightly rustfmt. From the
repository root, run these checks before opening a pull request.

```sh
mise format
mise run //:check
mise test
mise clippy
```

Run `cargo test -p keydo_lsp` to test just the language server plugin.
To try the [example editor](example_config/src/main.rs), follow the
[checkout instructions](README.md#try-it-from-a-checkout).

## Workspace

- `crates/` contains the editor, client and shared libraries.
- `plugins/` contains optional workspace members. Add a plugin to an editor’s
  dependencies and register it in the editor. The check task builds each plugin
  separately to catch missing dependencies or features.
- `example_config/` is the full example editor. The [starter](crates/keydo_cli/starter/)
  is a standalone project. The mise tasks test both against the checkout.

Add themes and queries under [runtime](crates/keydo_loader/runtime/) with their
license notices. Use `KEYDO_RUNTIME` to try changes without rebuilding the editor.

For packaging changes, run `cargo package --locked --workspace --exclude keydo_user_instance`
from a clean checkout.

See the [development principles](docs/development-principles.md) and
[guide to code comments](docs/code-comments.md).
