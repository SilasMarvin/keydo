use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginWrapper;
use keydo_core::plugin::RunnablePlugin;

use crate::Keydo;

#[derive(Default)]
pub struct KeydoBuilder {
    plugins: Vec<Box<dyn RunnablePlugin>>,
}

impl KeydoBuilder {
    pub fn build(self) -> Keydo {
        Keydo { plugins: self.plugins }
    }

    pub fn add_plugin<P: Plugin>(&mut self, mut plugin: P) -> &mut Self {
        // 1. Create a registrar for this specific plugin type
        let mut registrar = PluginRegistrar::<P>::new();

        // 2. Let the plugin register its hooks
        plugin.setup(&mut registrar);

        // 3. Wrap the plugin + listeners together
        let wrapper = PluginWrapper { instance: plugin, listeners: registrar.listeners };

        // 4. Store type-erased version
        self.plugins.push(Box::new(wrapper));
        self
    }
}
