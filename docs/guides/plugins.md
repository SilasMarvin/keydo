# Writing a Plugin

A plugin is a type that implements `Plugin`. It can be a module in your editor project or its own
crate. Start with a module.

This one counts the TODOs in a buffer when you press a key and after every save. Put it in
`src/todo_count.rs`.

```rust
//! Counts the TODOs in a buffer, on demand and after each save.

use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::buffer::BufferId;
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
    const ID: &'static str = "todo_count.count";
    const TITLE: &'static str = "Count TODOs";
    const DESCRIPTION: &'static str = "Count the TODOs in this buffer.";
    const CATEGORY: &'static str = "TODO";
    type Params = ();
    type Target = PluginTarget<TodoCountPlugin>;
}

register_action!(CountTodos, TodoCountPlugin::count);

impl TodoCountPlugin {
    fn count(&mut self, _: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        if let Some(id) = ctx.read_only().active_buffer_id() {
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

Run `cargo add anyhow`. In `src/main.rs`, declare the module, add the plugin and bind the action:

```rust
mod todo_count;

// In `build_editor`, with the other plugins:
.add_plugin(todo_count::TodoCountPlugin)?

// With your other bindings:
layer.bind::<EditorNormal>().action::<todo_count::CountTodos>().keys("Leader c");
```

## The parts

- **State** lives in fields of the plugin. Every handler gets `&mut self`.
- **Actions** are what keys and the command palette run. `PluginTarget` sends one to the plugin. An
  action can also target a widget; see [`register_action!`](../../crates/keydo_core/src/action/macros.rs).
- **Events** report what has happened. `registrar.on` listens for one.
- **`Requires`** names the plugins yours needs, such as `(LspPlugin,)`. An editor without them does
  not compile.
- **`ctx`** reaches everything else: buffers, the window, the configuration and
  `ctx.dispatch()`, which sends events and actions.

To find the events, search `keydo_core` for `impl Event for`. The most used are in
[`buffer/events.rs`](../../crates/keydo_core/src/buffer/events.rs) and
[`window/window.rs`](../../crates/keydo_core/src/window/window.rs).

## Slow work

Handlers run on the editor's only loop, so a slow one freezes every window. Clone `ctx.dispatch()`,
do the work on a thread and send the result back as an event of your own. The buffer can change in
the meantime, so check that the result still applies. [Dispatch ordering](../architecture.md#dispatch-ordering)
has the guarantees.

## Plugins to copy from

| To do this | Read |
| --- | --- |
| Pick from a list in the window | [`keydo_theme_picker`](../../plugins/keydo_theme_picker/src/lib.rs) |
| Pick from a list in a floating pane | [`keydo_buffer_list`](../../plugins/keydo_buffer_list/src/lib.rs) |
| Draw a popup and use timers | [`keydo_notification_toast`](../../plugins/keydo_notification_toast/src/lib.rs) |
| Work in the background and draw in the gutter | [`keydo_git`](../../plugins/keydo_git/src/lib.rs) |
| Attach marks and messages to text | [`keydo_lsp` diagnostics](../../plugins/keydo_lsp/src/diagnostic/mod.rs) |
| Add to the status line | [The starter](../../crates/keydo_cli/starter/src/status_line.rs) |
| Replace how editing works | [`keydo_simple_movement`](../../plugins/keydo_simple_movement/src/lib.rs) |

[Rendering](../rendering.md) covers widgets, inline text and decorations in depth.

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
    use keydo_core::test::runtime;
    use keydo_core::test::runtime::Recorder;
    use keydo_core::test::runtime::Stage;

    use super::*;

    #[test]
    fn counts_the_todos_in_the_buffer() {
        let sent = Arc::new(Recorder::default());
        let buffer = Buffer::builder().from_rope("notes", "TODO one\nTODO two\n".into()).build();
        let env = runtime::env(EditorConfig::default());
        let mut stage = Stage::new(env, buffer.unwrap(), sent.clone());

        stage.handle(|ctx| TodoCountPlugin.count(&(), ctx)).unwrap();

        assert_eq!(sent.take_events::<UserNotification>(), [Notification::info("2 TODOs")]);
    }
}
```

`Stage` can also press keys, type text, fire timers and return the screen as text. `Plugged` runs a
plugin's event handlers. Both are in [`test.rs`](../../crates/keydo_core/src/test.rs).
