# My Keydo editor

Edit `src/main.rs` to change plugins and keybindings. Run these commands from this
directory to validate the configuration and install the new binary.

```sh
cargo test
kdc --install --config .
```

Open a file with `kdc path/to/file`. Press `i` to insert text and `Esc` to return to
normal mode. In normal mode, `Ctrl+s` saves and `Ctrl+q` closes the window.

Inside tmux, Zellij or Rex, use `Space f` to find files and `Space /` to search their contents.

See [Keydo](https://github.com/SilasMarvin/keydo) for more examples.
