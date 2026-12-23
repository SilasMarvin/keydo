use keydo_core::buffer::events::BufferSaved;
use keydo_core::buffer::events::SavedFile;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;

/// Toasts each file as it is saved.
pub struct SavedToastPlugin;

impl Plugin for SavedToastPlugin {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.on::<BufferSaved>().call(Self::on_saved);
        Ok(())
    }
}

impl SavedToastPlugin {
    fn on_saved(&mut self, saved: &SavedFile, ctx: &mut CtxMut<'_, Global>) -> anyhow::Result<()> {
        let path = &saved.path;
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
        let notice = Notification::info(format!("Saved {name}"));
        ctx.dispatch().dispatch_event::<UserNotification>(notice);
        Ok(())
    }
}
