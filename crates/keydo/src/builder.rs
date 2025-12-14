use std::sync::Arc;

use keydo_core::action::ActionRegistry;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::mode::CoreNormal;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginWrapper;
use keydo_core::plugin::RunnablePlugin;
use keydo_core::settings::GlobalSettings;
use snafu::ResultExt;

use crate::Error;
use crate::Keydo;
use crate::PluginSetupSnafu;

pub struct KeydoBuilder {
    plugins: Vec<Box<dyn RunnablePlugin>>,
    settings: Arc<GlobalSettings>,
    actions: ActionRegistry,
    keymaps: KeymapRegistry,
    default_mode: ModeId,
}

impl KeydoBuilder {
    pub fn new(settings: GlobalSettings) -> Self {
        Self {
            plugins: Vec::new(),
            settings: Arc::new(settings),
            actions: ActionRegistry::new(),
            keymaps: KeymapRegistry::new(),
            default_mode: ModeId::new(CoreNormal::ID),
        }
    }

    pub fn build(self) -> Keydo {
        Keydo {
            plugins: self.plugins,
            settings: self.settings,
            actions: Arc::new(self.actions),
            keymaps: Arc::new(self.keymaps),
            default_mode: self.default_mode,
        }
    }

    pub fn actions_mut(&mut self) -> &mut ActionRegistry {
        &mut self.actions
    }

    pub fn keymaps_mut(&mut self) -> &mut KeymapRegistry {
        &mut self.keymaps
    }

    pub fn set_default_mode(&mut self, mode: ModeId) -> &mut Self {
        self.default_mode = mode;
        self
    }

    pub fn add_plugin<P: Plugin>(&mut self, mut plugin: P) -> Result<&mut Self, Error> {
        // 1. Create a registrar for this specific plugin type
        let mut registrar =
            PluginRegistrar::<P>::new(self.settings.as_ref(), &mut self.actions, &mut self.keymaps);

        // 2. Let the plugin register its hooks
        plugin.setup(&mut registrar).with_context(|_| {
            let plugin_name = std::any::type_name::<P>();
            PluginSetupSnafu { plugin_name }
        })?;

        // 3. Wrap the plugin + listeners together
        let wrapper = PluginWrapper {
            instance: plugin,
            listeners: registrar.listeners,
            action_handlers: registrar.action_handlers,
        };

        // 4. Store type-erased version
        self.plugins.push(Box::new(wrapper));
        Ok(self)
    }
}
