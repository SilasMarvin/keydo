//! Short names for actions.

use anyhow::ensure;
use keydo_core::action::Action;
use keydo_core::action::ActionId;
use keydo_core::catalog::Catalog;
use keydo_core::catalog::Catalogs;
use keydo_core::catalog::Entry;

/// Another name for an action, to type in the palette in place of its ID.
///
/// A plugin adds one in `setup` with `registrar.catalog_mut::<CommandAlias>().set(..)`, and an
/// editor adds or removes them with its builder's `catalog_mut`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandAlias {
    name: String,
    pub(crate) action: ActionId,
}

impl CommandAlias {
    /// `name` for `A`, which does nothing unless the plugin `A` belongs to is loaded.
    pub fn to<A: Action>(name: impl Into<String>) -> Self {
        Self { name: name.into(), action: ActionId::of::<A>() }
    }
}

impl Entry for CommandAlias {
    const KIND: &'static str = "command alias";

    fn name(&self) -> &str {
        &self.name
    }

    fn bundled() -> Vec<Self> {
        Vec::new()
    }

    fn validate(catalog: &Catalog<Self>, _: &Catalogs) -> anyhow::Result<()> {
        for alias in catalog.iter() {
            let name = &alias.name;
            ensure!(
                !name.is_empty() && !name.contains(|ch: char| ch.is_whitespace() || ch == '.'),
                "`{name}` cannot be typed as one word, or looks like an action's ID"
            );
        }
        Ok(())
    }
}
