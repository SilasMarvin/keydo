//! Short names for actions, to type in the command palette in place of their ids.
//!
//! A plugin adds one with
//! [`PluginRegistrar::alias`](crate::plugin::registrar::PluginRegistrar::alias) and an editor with
//! [`EditorBuilder::alias`](crate::editor::EditorBuilder::alias). Neither compiles for an action
//! whose plugin is missing. The catalog of [`Alias`] can list and remove them.

use anyhow::ensure;
use snafu::Snafu;

use super::Action;
use super::ActionId;
use crate::catalog::Catalog;
use crate::catalog::Catalogs;
use crate::catalog::Entry;

/// Another name for an action. What follows it is the action's arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alias {
    name: String,
    action: ActionId,
}

impl Alias {
    /// The `alias` methods call this once they have checked that `A` is there to run.
    pub(crate) fn unchecked<A: Action>(name: impl Into<String>) -> Self {
        Self { name: name.into(), action: ActionId::of::<A>() }
    }

    pub fn action(&self) -> ActionId {
        self.action
    }
}

impl Entry for Alias {
    const KIND: &'static str = "alias";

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
                !name.is_empty() && !name.contains(char::is_whitespace),
                "'{name}' for {} is not one word",
                alias.action.as_str()
            );
        }
        Ok(())
    }
}

/// An alias that could not run its action.
#[derive(Debug, Snafu)]
#[snafu(visibility(pub(super)))]
#[non_exhaustive]
pub enum AliasError {
    #[snafu(display(
        "The alias '{name}' runs {}, which no added plugin provides",
        action.as_str()
    ))]
    #[non_exhaustive]
    UnknownAliased { name: String, action: ActionId },

    #[snafu(display(
        "The alias '{name}' runs {}, which the command palette does not list",
        action.as_str()
    ))]
    #[non_exhaustive]
    HiddenAction { name: String, action: ActionId },

    #[snafu(display("The alias '{name}' for {} is already an action's id", action.as_str()))]
    #[non_exhaustive]
    IsActionId { name: String, action: ActionId },
}
