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
