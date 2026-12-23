# Keydo

Keydo is a Rust library for building terminal text editors. An editor is a user's own Cargo
project, usually in `~/.config/keydo`, that depends on the crates here. Read what fits your task.

- **Building or changing an editor:** [Configuration](docs/guides/configuration.md), and the other
  [guides](docs/guides/) as needed. Work in the user's project and leave this repo alone.
- **Adding a feature or writing a plugin:** [Writing a plugin](docs/guides/plugins.md). The
  bundled [plugins](plugins/) are the best examples, so look at one like yours first.
- **Working on Keydo itself:** [Contributing](CONTRIBUTING.md). Read it before changing this repo.

The code is the source of truth for actions, events and default keys. Look in the `src` of the
plugin you are using.
