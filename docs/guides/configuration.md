# Configuring Your Editor

Your editor is a Rust program. `kdc --setup` creates it in `~/.config/keydo`, or in
`$XDG_CONFIG_HOME/keydo` if that is set. Its `main` runs the editor that `build_editor` builds:

```rust
#[tokio::main]
async fn main() -> Result<(), keydo::Error> {
    keydo::run(build_editor).await
}
```

`build_editor` in `src/main.rs` does four things:

1. Creates a `GlobalConfig` with a movement system, a multiplexer, the leader key and settings.
2. Starts an `EditorBuilder` from it and adds plugins with `add_plugin`.
3. Binds keys in a keymap layer.
4. Returns `Ok(builder.build()?)`, where `build()` checks the result and gives the `Editor`.

`build_editor` returns `keydo::Error`, which converts from the builder's, a catalog's and a keymap
edit's errors, so `?` works on each. `keydo::run` installs logging from `KEYDO_LOG` and
`KEYDO_LOG_PATH` before it calls `build_editor`, so a config does not set it up, and a warning
building logs, such as a missing theme with a fallback, reaches the log.

A helper that adds plugins takes or returns an `EditorBuilder<Unchecked>`, both from
`keydo_core::editor`; call `.unchecked()` on the builder first. The typed builder's own type cannot
be named once a plugin is added, and an unchecked builder checks requirements in `build()` instead.

After a change, test and install it:

```sh
cd ~/.config/keydo
cargo test
kdc --install --config .
```

`cargo test` builds the editor, which catches mistakes the compiler cannot, such as an invalid key.
A running server keeps the old build. Save your work and close every window in the project, then
open it again.

To add a published plugin, run `cargo add` and pass it to `add_plugin`. To write your own, see
[Writing a plugin](plugins.md). If it requires
another plugin you have not added, `build()` does not compile.

## Movement

Movement decides how keys edit text and which modes the editor has. It comes in two parts that go
together: a factory in `GlobalConfig` and a plugin that binds the default keys. Each crate's README
lists its keys.

| Crate | Factory and plugin | Modes | Keys |
| --- | --- | --- | --- |
| [`keydo_helix_movement`](../../plugins/keydo_helix_movement/README.md) | `HelixMovementFactory`, `HelixMovementPlugin` | `EditorNormal`, `EditorInsert`, `EditorSelect` | Helix |
| [`keydo_simple_movement`](../../plugins/keydo_simple_movement/README.md) | `SimpleMovementFactory`, `SimpleMovementPlugin` | `Editing` | Arrows, `Shift` to select, `Ctrl+c`, `Ctrl+v`, `Ctrl+z` |
| [`keydo_vim_movement`](../../plugins/keydo_vim_movement/README.md) | `VimMovementFactory`, `VimMovementPlugin` | `EditorNormal`, `EditorInsert`, `EditorVisual`, `EditorVisualLine`, `EditorVisualBlock`, `EditorOperatorPending` | Vim, after Neovim |

`kdc --setup` asks how you want to edit. To skip the menu, pass `--movement` with `helix`, `vim`,
`simple` or `none`. Pick `none` to build your own in `src/movement.rs`.

To switch later, change the factory and the plugin:

```rust
let config = GlobalConfig::new(Arc::new(VimMovementFactory), keydo_multiplexer::detect());
let builder = EditorBuilder::new(config)
    .add_plugin(VimMovementPlugin)?;
```

Add the plugins that its `Requires` lists too.

Bind your own keys in the modes of the movement you use. Modes of the same name in two crates are
different types, and so are the actions that go between them, such as `ExitInsertMode`.

Choose a leader that the mode you bind it in does not need. `Space` works in a normal mode, where it
takes the place of Vim's `Space`. Simple movement types in its only mode, so use a chord such as
`Ctrl+k`.

`keydo_git` binds its default keys in Helix’s modes, so bind your own under other movement. Search
keys belong to the movement: Helix and Vim bind theirs, and simple movement has none. The editors
`kdc --setup` creates already have keys for both.

To write your own, implement `EditorMovementFactory` and `EditorMovement`.
[`keydo_simple_movement`](../../plugins/keydo_simple_movement/src/lib.rs) is the smaller example.
The `Editor` can scroll, and reshape and edit the selection. `keydo_core::movement` finds brackets
and pairs. Apply a motion of your own to every selection with `Editor::transform_selection`, or
`Editor::transform_selection_by_row` when it depends on how lines wrap.

The `Editor`'s methods that use where the cursor is, such as `Editor::move_line_down`, take it to be
a block on a character. To move a caret between characters by row, use `visual_target` or
`textual_target` from `keydo_core::movement::vertical` with `Editor::transform_selection_by_row`.

For Helix's motions and text objects, depend on `keydo_helix_movement` and use its `motion` and
`textobject` modules.

### Repeating

A movement can record what is typed, completions and snippets included, and type it again at every
cursor, as `.` does in Vim and Helix. Without modes, have your `EditorMovement` always record:

```rust
fn records_for(&self) -> Option<TypeId> {
    Some(TypeId::of::<MyMovement>())
}
```

Then a key repeats what was last typed or changed in one place, and one undo takes it back:

```rust
if let Some(typed) = editor.recording::<MyMovement>() {
    editor.repeat(&typed, 1, config, runtime);
}
```

With an insert mode, record from entering it to leaving it, and keep what was typed with the key that
started it:

```rust
editor.start_recording::<MyMovement>(); // on entering
let typed = editor.stop_recording::<MyMovement>(); // on leaving
```

To repeat both as one undo step:

```rust
editor.as_one_undo(|editor| {
    enter_as_before(editor); // unless `typed.moved_away()`
    editor.repeat(&typed, 1, config, runtime);
    editor.drop_unused_indentation(runtime);
});
```

Stop the recording in an action sent once the mode has changed, so that what other plugins put in as
it changes is recorded too.
[`last_insert.rs`](../../plugins/keydo_helix_movement/src/last_insert.rs) is an example.

An edit is repeated as the text it put in at the cursor unless it says how to make it again:

- **What `EditorView::edit` types** is worked out again, so Enter indents for where it is repeated.
- **Typing of your own**, such as closing a bracket as it opens, goes in `EditorView::edit_by`.
- **An action** goes in `Editor::perform`, whether it edits, moves the cursor or both. Its closure is
  run again where it is repeated. The `Editor`'s own methods that edit do this themselves, such as
  `Editor::indent`, and `Editor::delete_to` for keys such as `Ctrl+w`.

```rust
editor.perform(|editor, _, runtime| my_edit(editor, runtime), config, runtime);
```

What was typed over a selection goes over what is selected where it is repeated. Deleting what was
just typed, with Backspace or `Editor::delete_to`, deletes as many characters again. Text another
plugin puts in at the cursor counts as typed, as a completion does.

A key that changes nothing, such as Backspace at the start of the buffer, is not recorded, nor is a
deletion or a move that is not performed. Typing elsewhere after such a move, or in another buffer,
starts the recording over. For a macro, `Recording::moved_away` then says that its start is missing.

Several recordings can go on at once, each named by a type. To name macros as the editor runs, keep
each `Recording` under its name once it is stopped.
[These tests](../../plugins/keydo_simple_movement/tests/repeating.rs) have movements that overtype,
pair brackets, record macros and more.

## Modes

A mode is a Rust type that belongs to one kind of widget. The focused widget is always in one mode,
and only that mode’s bindings apply. The editor’s modes come from the movement plugin. Other
widgets have their own, such as `Splash` for the splash screen.

Keys that match no binding go to the widget. In `EditorInsert` they are typed as text, and in
`EditorNormal` they do nothing.

Some popups over the editor also take bindings, such as `keydo_lsp::completion::CompletionList`.
Theirs come before the mode’s while the popup is open.

## Bindings

A binding names a mode, what to run and the keys. The starter already pushes a layer for yours after
adding its plugins:

```rust
let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);

// Run an action.
layer.bind::<EditorNormal>().action::<OpenFileSearch>().keys("Leader o");

// Run an action with parameters.
layer.bind::<EditorNormal>().action_with::<ToggleSoftWrap>(Switch::On).keys("Leader z");

// Run code. This leaves insert mode and saves.
layer
    .bind::<EditorInsert>()
    .func(|ctx| {
        ctx.dispatch_action_here::<ExitInsertMode>(());
        ctx.dispatch_action_here::<SaveBuffer>(SaveBufferArgs::default());
        Ok(())
    })
    .title("Save and Exit Insert Mode")
    .keys("j k");
```

An action is a type exported by the plugin that provides it, and that plugin must be added. The
command palette lists actions by title. To find the type, search the plugin’s source for the title.

### Titles

A binding is listed by its action's title, and one that runs code as "Inline Action". Give it a title
of its own when it runs code, or when its parameters set it apart from the action's other bindings:

```rust
layer
    .bind::<EditorNormal>()
    .action_with::<ToggleSoftWrap>(Switch::On)
    .title("Turn On Soft Wrap")
    .keys("Leader z");
```

### Groups

Bindings that share a prefix are a group. Give it a title, and bind keys in it without the prefix:

```rust
let mut windows = layer.group::<EditorNormal>("Leader x").title("Window");
windows.action::<CloseWindow>().keys("q"); // Leader x q

let mut open = windows.group("o").title("Open");
open.action::<OpenFileSearch>().keys("f"); // Leader x o f
```

Groups are open. Any layer can add to one, and a binding written in full, such as `Leader x n`, is in
the group too. A group belongs to one mode, so give it a title in each mode that has its keys.

```rust
// Add to a plugin's group.
layer.group::<EditorNormal>("Leader g").action::<OpenLiveGrep>().keys("/");

// Change its title.
layer.group::<EditorNormal>("Leader g").title("Version Control");
```

If the prefix is itself bound, that binding waits for the next key. The starter binds `Leader b`, so
move that binding before you make a `Leader b` group.

### The key menu

`keydo_which_key`, which the starter adds, lists the keys that can come next while a sequence is
unfinished, or while an action waits for one of several, such as `m i`. It works in every mode. If
you bind a sequence that starts with a letter in a mode where you type, such as `j k` above, the
menu opens at every `j`. Hide it in that mode by changing the starter's line to:

```rust
.add_plugin(WhichKeyPlugin::default().hide_in::<EditorInsert>())?
```

### Keys

Separate the keys of a sequence with spaces and join modifiers with `+`, as in `g d`, `Ctrl+s` or
`Leader f`.

- Modifiers are `Ctrl`, `Alt`, `Shift`, `Super`, `Hyper` and `Meta`.
- Named keys are `Space`, `Enter`, `Esc`, `Tab`, `Backspace`, `Delete`, `Insert`, `Home`, `End`,
  `PageUp`, `PageDown`, `Left`, `Right`, `Up`, `Down` and `F1` to `F24`.
- Write a shifted character as itself: `G`, not `Shift+g`. `Shift+Tab` is fine.
- `Leader` stands for `config.leader`.

Many terminals send:

- `Ctrl+i` as `Tab`
- `Ctrl+m` and `Ctrl+j` as `Enter`
- `Ctrl+h` as `Backspace`

### Removing default keys

Take a plugin's default keys from the builder and remove what you do not want:

```rust
let git = builder.default_keys::<GitPlugin, _>();

// Remove one binding.
git.unbind::<EditorNormal>("Leader g d")?;

// Remove a group: its title and every binding under the prefix.
git.unbind_group::<EditorNormal>("Leader g")?;

// Remove every binding in one mode.
git.clear::<EditorNormal>();

// Remove every binding in every mode.
git.clear_all();
```

`clear_all` also removes the keys inside the plugin's own widgets, such as `Enter` and `Esc` in a
picker, so bind replacements. To free only the editor's keys, use `clear` with each editor mode.

`unbind` and `unbind_group` take the keys as the plugin wrote them, with `Leader` rather than the key
it stands for. They fail at the call if the plugin does not bind them, so `cargo test` reports a
default that changed. Naming a plugin you have not added does not compile.

### Which binding wins

When two layers bind the same keys in the same mode, the higher priority wins. Between equal
priorities, the later layer wins.

- Plugins’ default keys: 0, in the order added
- The starter’s layer: 100

There is no timeout. If a sequence is the start of a longer one, Keydo waits for the next key. Bind
`g` and it runs only after a key that does not continue `g d`, `g g` or another `g` sequence.

## Command aliases

An alias is a short name for an action, to type in the command palette. Helix and Vim
movement add `w`, `q` and others. After adding your plugins, add your own or remove one of theirs:

```rust
builder.alias::<FormatBuffer, _>("fmt");
builder.catalog_mut::<Alias>().remove("q")?;
```

What you type after an alias is the action's arguments. An alias replaces any other of its name. It
does not compile if the action's plugin was not added.

## Settings

Set defaults on `config` before creating the builder.

```rust
config.theme = ThemeConfig::new("tokyo_night");
config.editor.scrolloff = 5;
config.editor.soft_wrap.enable = true;
```

Soft wrap uses the window's width. To wrap at `config.editor.text_width`, 80 by default, also set
`config.editor.soft_wrap.wrap_at_text_width`. A language's own settings can override both.

The starter sets `config.theme = ThemeConfig::from_env()` instead, which reads the theme's name from
`KEYDO_THEME`. See [Themes](languages-and-themes.md#themes).

[`GlobalConfig` and `EditorConfig`](../../crates/keydo_core/src/config/mod.rs) list every setting.
Actions in `keydo_core_actions::settings`, such as `ToggleSoftWrap`, change some of them until the
server stops.
