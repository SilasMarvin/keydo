//! Plugin dispatch: pairs the loaded plugins with the actions each one owns, built once when the
//! editor is assembled.

use std::any::TypeId;

use ahash::HashMap;
use ahash::HashMapExt;

use crate::action::ActionId;
use crate::action::registry::ActionKind;
use crate::action::registry::ActionRegistry;
use crate::plugin::wrapper::RunnablePlugin;
use crate::provider::AnyRequest;
use crate::provider::Registry;

/// A registered plugin action whose plugin was not added, as
/// [`EditorBuilderError::MissingPluginForAction`](crate::editor::EditorBuilderError::MissingPluginForAction) lists
/// it.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MissingPluginOwner {
    pub action_id: ActionId,
    pub type_id: TypeId,
    pub owner_name: &'static str,
}

/// The set of loaded plugins paired with a dispatch table that resolves every
/// registered `ActionKind::Plugin` action to its owner plugin slot.
pub(crate) struct PluginRegistry {
    plugins: Vec<Box<dyn RunnablePlugin>>,
    action_to_plugin: HashMap<ActionId, usize>,
    request_to_plugin: HashMap<TypeId, HashMap<&'static str, usize>>,
}

impl PluginRegistry {
    /// Validate that every registered `ActionKind::Plugin` action's owner
    /// plugin is present in `plugins` and build the dispatch table in a single
    /// pass.
    pub fn new(
        plugins: Vec<Box<dyn RunnablePlugin>>,
        actions: &ActionRegistry,
        registry: &Registry,
    ) -> Result<Self, Vec<MissingPluginOwner>> {
        // Build a TypeId -> slot map. Duplicate TypeIds are rejected upstream
        // by `EditorBuilder::add_plugin`, so collapsing via `insert` is safe.
        let mut type_id_to_index: HashMap<TypeId, usize> = HashMap::with_capacity(plugins.len());
        for (idx, plugin) in plugins.iter().enumerate() {
            type_id_to_index.insert(plugin.type_id(), idx);
        }

        let mut action_to_plugin: HashMap<ActionId, usize> = HashMap::new();
        let mut missing: Vec<MissingPluginOwner> = Vec::new();

        for registered in actions.actions() {
            let ActionKind::Plugin { owner, owner_name } = &registered.kind else { continue };
            match type_id_to_index.get(owner).copied() {
                Some(idx) => {
                    action_to_plugin.insert(registered.id, idx);
                }
                None => missing.push(MissingPluginOwner {
                    action_id: registered.id,
                    type_id: *owner,
                    owner_name,
                }),
            }
        }

        let request_to_plugin = registry.served.iter().map(|(kind, names)| {
            let owners = names
                .iter()
                .filter_map(|(name, (owner, _))| Some((*name, *type_id_to_index.get(owner)?)));
            (*kind, owners.collect())
        });
        let request_to_plugin = request_to_plugin.collect();

        if missing.is_empty() {
            Ok(Self { plugins, action_to_plugin, request_to_plugin })
        } else {
            Err(missing)
        }
    }

    /// Mutably borrow the loaded plugins.
    pub fn plugins_mut(&mut self) -> &mut [Box<dyn RunnablePlugin>] {
        &mut self.plugins
    }

    /// Mutably borrow the plugin for the specific ActionId
    pub fn plugin_mut_for_action(
        &mut self,
        action: ActionId,
    ) -> Option<&mut Box<dyn RunnablePlugin>> {
        self.dispatch(action).and_then(|index| self.plugins.get_mut(index))
    }

    /// Mutably borrow the plugin that serves `request`.
    pub fn plugin_mut_for_request(
        &mut self,
        request: &AnyRequest,
    ) -> Option<&mut Box<dyn RunnablePlugin>> {
        let index = *self.request_to_plugin.get(&request.kind)?.get(&*request.name)?;
        self.plugins.get_mut(index)
    }

    /// Returns the index of the plugin that owns `action`, or `None` if
    /// `action` is not registered as `ActionKind::Plugin`.
    pub fn dispatch(&self, action: ActionId) -> Option<usize> {
        self.action_to_plugin.get(&action).copied()
    }

    /// Number of loaded plugins.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.plugins.len()
    }

    /// True if no plugins are loaded.
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }
}

#[cfg(test)]
pub(crate) mod tests;
