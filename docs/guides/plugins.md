# Writing a Plugin

A plugin is a type that implements `Plugin`. It can be a module in your editor project or its own
crate. Start with a module.

## Start from a similar plugin

The bundled plugins are the best reference. Find the one closest to what you want and see how it
and its tests work. This guide shows how the parts fit together, and the code has the details.

| To do this | Read |
| --- | --- |
| Pick from a list inside the window | [`keydo_theme_picker`](../../plugins/keydo_theme_picker/src/lib.rs) |
| Pick from a list in a floating pane | [`keydo_buffer_list`](../../plugins/keydo_buffer_list/src/plugin.rs), then its `widget` and `actions` modules |
| Search in the background and fill a list | [`keydo_live_grep`](../../plugins/keydo_live_grep/src/lib.rs) |
| Draw a popup that goes away on a timer | [`keydo_notification_toast`](../../plugins/keydo_notification_toast/src/lib.rs) |
| Show the keys that can come next, or draw a popup from the window's state alone | [`keydo_which_key`](../../plugins/keydo_which_key/src/lib.rs) |
| Run work on a thread and draw in the gutter | [`keydo_git`](../../plugins/keydo_git/src/lib.rs) |
| Format a buffer for core | [`keydo_lsp` formatting](../../plugins/keydo_lsp/src/format/mod.rs) |
| Attach messages to lines of text | [`keydo_lsp` diagnostics](../../plugins/keydo_lsp/src/diagnostic/mod.rs) |
| Add to the status line | [The starter](../../crates/keydo_cli/starter/src/status_line.rs) |
| Replace how editing works | [`keydo_simple_movement`](../../plugins/keydo_simple_movement/src/lib.rs) |

The rest are in [`plugins/`](../../plugins/). [Rendering](../rendering.md) covers widgets, inline
text and decorations in depth.

## A small plugin

This one counts the TODOs in a buffer when you press a key and after every save. Put it in
`src/todo_count.rs`.

```rust
//! Counts the TODOs in a buffer, on demand and after each save.

use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::buffer::events::BufferSaved;
use keydo_core::buffer::events::SavedFile;
use keydo_core::buffer::store::BufferReads;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::dispatch::DispatchBus;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::register_action;
use keydo_types::BufferId;

pub struct TodoCountPlugin;

impl Plugin for TodoCountPlugin {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.on::<BufferSaved>().call(Self::on_saved);
        Ok(())
    }
}

/// Bind this to a key, or run it from the command palette.
pub struct CountTodos;

impl Action for CountTodos {
    const ID: &'static str = "todo_count.count_todos";
    const TITLE: &'static str = "Count TODOs";
    const DESCRIPTION: &'static str = "Count the TODOs in this buffer.";
    const CATEGORY: &'static str = "TODO";
    type Params = ();
    type Target = PluginTarget<TodoCountPlugin>;
}

register_action!(CountTodos, TodoCountPlugin::count);

impl TodoCountPlugin {
    fn count(&mut self, _: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        if let Some(id) = ctx.active_buffer_id() {
            report(id, ctx.read_only().buffers(), ctx.dispatch());
        }
        Ok(())
    }

    fn on_saved(&mut self, saved: &SavedFile, ctx: &mut CtxMut<'_, Global>) -> anyhow::Result<()> {
        report(saved.buffer_id, ctx.read_only().buffers(), ctx.dispatch());
        Ok(())
    }
}

fn report(id: BufferId, buffers: &BufferReads, dispatch: &DispatchBus) {
    let Some(buffer) = buffers.get(id) else { return };
    let count = buffer.read().rope().to_string().matches("TODO").count();
    let notice = Notification::info(format!("{count} TODOs"));
    dispatch.dispatch_event::<UserNotification>(notice);
}
```

Run `cargo add anyhow keydo_types`. In `src/main.rs`, declare the module, add the plugin and bind the action:

```rust
mod todo_count;

// In `build_editor`, with the other plugins:
.add_plugin(todo_count::TodoCountPlugin)?

// With your other bindings:
layer.bind::<EditorNormal>().action::<todo_count::CountTodos>().keys("Leader T");
```

Pick keys that do not start a longer binding. `Leader g` would wait for another key, because the
git plugin binds `Leader g n`.

## The parts

- **State** lives in fields of the plugin. Its handlers get `&mut self`.
- **Actions** are what keys and the command palette run. An action's `ID` ignores ASCII case, so
  registering one whose id differs from another only in case fails. Prefix it with your plugin's
  name, as in `todo_count.count`. `PluginTarget` sends an action to the plugin. An
  action can also target a widget or an attachment; see [`register_action!`](../../crates/keydo_core/src/action/macros.rs).
  A widget's action can also wait for the next key. Return `WidgetActionOutcome::choose_key` to take
  one of several keys, which the key menu lists, as `m i` does for a
  [text object](../../plugins/keydo_helix_movement/src/actions/textobject.rs). Return `read_char` to
  take any character, as `f` does.
- **`setup`** runs while the editor is being built. Return an error for a problem that should stop
  the editor, and log a warning with `tracing::warn!` for one it can run with.
- **Events** report what has happened. `registrar.on` listens for one.
- **`Requires`** names the plugins yours needs, such as `(LspPlugin,)`. An editor without them does
  not compile, or does not build if it uses `unchecked()`.
- **`ctx`** reaches everything else: buffers, the window, the configuration and
  `ctx.dispatch()`, which sends events and actions.

Keydo and its plugins each define events, so search the codebase for the one you need. The most used
are in [`buffer/events.rs`](../../crates/keydo_core/src/buffer/events.rs) and
[`window/mod.rs`](../../crates/keydo_core/src/window/mod.rs).

## Naming actions

- The type is a verb phrase that makes sense without its crate: `CountTodos`, `RestartLeanFile`.
- The id is the crate and the type in snake case, `keydo_git.goto_next_hunk`. The title is the type's
  words, "Go to Next Hunk", with `Prev` written "Previous" and `Char` "Character".
- `Goto` goes to a place or to the next of a kind: `GotoLineEnd`, `GotoNextHunk`. `Move` steps by a unit
  or to a word or paragraph: `MoveCharLeft`, `MoveToNextWordStart`. In a plugin that extends
  selections, `Extend` or `Select` replaces the verb: `ExtendToLineEnd`.
- Something that is on or off is one action, `ToggleBlame`, whose params are a
  [`Switch`](../../crates/keydo_core/src/action/switch/mod.rs). It takes `on`, `off` or `toggle`, and
  toggles without one. A setting with a value is `SetScrolloff`.
- Commands people look up by name are separate actions, such as `PasteAfter` and `PasteBefore`. Use
  params for a value or an option, and give them a default when one choice is usual.
- A picker usually has `OpenHunks`, a hidden `ShowHunks` that puts it in the current window, and `CancelHunks`.
  Its rows have `NextHunkItem`, `PrevHunkItem` and `OpenSelectedHunk`. One that can open a row in a new
  pane takes `keydo_picker::OpenSelectionArgs`.
- In a prompt, Enter is `ConfirmSearch` and Esc is `CancelSearch`.
- Set `SEARCHABLE` to `false` for an action that works only inside a picker, prompt or popup, or that
  only plugins send.
- The description is a sentence that starts with a verb and says what the action does.

## Default keys

Bind default keys in `setup`:

```rust
registrar.default_keys().bind::<TodoList>().action::<CloseTodos>().keys("Esc");
```

Users can [remove](configuration.md#removing-default-keys) any of them, and their own bindings win.

Bind what your own widgets need, such as `Enter` and `Esc` in a picker. Bind in the editor's modes
only when the keys are the point of the plugin, as in `keydo_vim_movement`. Otherwise export the
action and let the user choose its keys.

Put several keys under one prefix in a [group](configuration.md#groups). If your plugin does bind in
the editor's modes, and the keys are the same in each, write them once:

```rust
fn bind_keys<M: BindingScope>(layer: &mut KeymapLayer) {
    let mut notes = layer.group::<M>("Leader n").title("Notes");
    notes.action::<NewNote>().keys("n");
    notes.action::<FindNote>().keys("f");
}

// In `setup`:
bind_keys::<EditorNormal>(registrar.default_keys());
bind_keys::<EditorSelect>(registrar.default_keys());
```

## Aliases

An alias is a short name to type for an action in the command palette. Add one in `setup`:

```rust
registrar.alias::<SaveBuffer, _>("w");
```

The action has to be a widget's, an attachment's, your plugin's own or that of a plugin in your
`Requires`. A later plugin's alias replaces an earlier one of the same name, and users can replace or
[remove](configuration.md#command-aliases) any of them.

## Slow work

Handlers run on the editor's only loop, so a slow one freezes every window. Clone `ctx.dispatch()`,
do the work on a thread and send the result back as an event of your own. The buffer can change in
the meantime, so check that the result still applies. [Dispatch ordering](../architecture.md#dispatch-ordering)
has the guarantees.

## Marks

A mark is a range of a buffer that moves with the text, for anything that belongs to a place in a
file: a bookmark, a diagnostic, a review comment. Each kind has a namespace of its own, which gives
its name, what each mark carries and how its marks behave:

```rust
struct Bookmarks;

impl MarkNamespace for Bookmarks {
    const NAME: &'static str = "bookmarks";
    type Payload = String;

    fn defaults() -> MarkOptions {
        MarkOptions::new().with_when_erased(WhenErased::Hide)
    }
}

let id = buffer.marks_mut().get_mut::<Bookmarks>().insert(range, "start here".into());
```

`range` is a `keydo_stdx::range::Range`. It counts characters, and is cut short where it runs past the
end of the text. One wholly past the end becomes a point there. The log warns of the first such range
in each namespace of a buffer. Read marks back from `buffer.marks().get::<Bookmarks>()`: `get(id)`
says where one is now, `payload(id)` what it carries, and `overlapping_with(range)` yields both for
every mark in a range.

[`MarkOptions`](../../crates/keydo_core/src/mark/mod.rs) says whether text typed at either end of a
mark joins it. `when_erased` says what happens once none of the text under a mark is left, whether it
was deleted or replaced:

- **`Keep`**, the default, leaves the mark where the text was.
- **`Hide`** hides it until undo brings the text back. Use it for what a user made. No query returns a
  hidden mark; `is_hidden` tells one from a mark that was removed. Remove those you are done with.
- **`Remove`** removes it, and undo does not bring it back. Use it for what your plugin works out again
  after an edit.

An edit that replaces the whole file, as some formatters make, erases every mark in it.

A mark with no text under it is never erased. To have one go with its line, cover the whole line and
its line ending.

## Testing

`keydo_core` can run a plugin without a terminal. Turn that on for tests:

```sh
cargo add --dev keydo_core --features test-support
```

A `Stage` is one window over one buffer, and a `Recorder` keeps what the plugin sends:

```rust
#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use keydo_core::buffer::core::Buffer;
    use keydo_core::config::EditorConfig;
    use keydo_core::test::engine;
    use keydo_core::test::engine::Recorder;
    use keydo_core::test::engine::Stage;

    use super::*;

    #[test]
    fn counts_the_todos_in_the_buffer() {
        let sent = Arc::new(Recorder::default());
        let buffer = Buffer::builder().from_rope("notes", "TODO one\nTODO two\n".into()).build();
        let env = engine::env(EditorConfig::default());
        let mut stage = Stage::new(env, buffer.unwrap(), sent.clone());

        stage.handle(|ctx| TodoCountPlugin.count(&(), ctx)).unwrap();

        assert_eq!(sent.take_events::<UserNotification>(), [Notification::info("2 TODOs")]);
    }
}
```

`Stage` can also press keys, type text and return the screen as text. An action that
waits for a key gets the next one, as in the editor. Three limits to know:

- `press` runs widget actions. It sends a plugin's action to the `Recorder` without running it, so
  call the handler as above.
- `press` panics on a key bound with `.func` or to an attachment's action.
- To test an event handler, wrap the plugin in `Plugged` and pass it to `Stage::deliver`.

All of these are in [`keydo_core::test`](../../crates/keydo_core/src/test/mod.rs).
