use std::collections::HashSet;
use std::sync::OnceLock;

use ahash::AHashMap;
use nonempty::NonEmpty;
use tracing::error;

use crate::tui::widget::Focusable;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModeId(&'static str);

impl std::fmt::Display for ModeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl ModeId {
    pub const fn new(id: &'static str) -> Self {
        Self(id)
    }

    pub const fn of<M: Mode>() -> Self {
        Self(M::ID)
    }

    pub const fn as_str(self) -> &'static str {
        self.0
    }

    pub fn title(self) -> &'static str {
        let registry = mode_registry();
        if let Some(metadata) = registry.get(self) {
            return metadata.title;
        }
        report_missing_mode(self);
        "unknown"
    }

    pub fn description(self) -> &'static str {
        let registry = mode_registry();
        if let Some(metadata) = registry.get(self) {
            return metadata.description;
        }
        report_missing_mode(self);
        "unknown"
    }

    /// Whether digit keys accumulate a count prefix in this mode.
    pub fn counts(self) -> bool {
        let registry = mode_registry();
        if let Some(metadata) = registry.get(self) {
            return metadata.counts;
        }
        report_missing_mode(self);
        false
    }
}

/// A mode is always tied to a specific widget type.
pub trait Mode: Send + Sync + 'static {
    const ID: &'static str;
    const TITLE: &'static str;
    const DESCRIPTION: &'static str;
    /// Whether digit keys accumulate a count prefix (`3w`) instead of being
    /// matched and replayed like any other key. Must stay off for modes
    /// where digits are text input.
    const COUNTS: bool = false;
    type Widget: Focusable;
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ModeMetadata {
    pub(crate) id: ModeId,
    pub(crate) title: &'static str,
    pub(crate) description: &'static str,
    pub(crate) counts: bool,
}

/// What `register_mode!` expands to, reached through `__private`.
pub(crate) mod registration {
    use std::any::TypeId;

    use super::Mode;
    use super::ModeId;
    use super::ModeMetadata;
    use crate::keymap::KeyScope;

    /// What `register_mode!` submits.
    #[derive(Debug, Clone, Copy)]
    pub struct ModeRegistration {
        pub(super) metadata: ModeMetadata,
    }

    impl ModeRegistration {
        pub const fn new<M: Mode>() -> Self {
            Self {
                metadata: ModeMetadata {
                    id: ModeId::of::<M>(),
                    title: M::TITLE,
                    description: M::DESCRIPTION,
                    counts: M::COUNTS,
                },
            }
        }
    }

    /// The scope the bindings of `M` are live in.
    pub fn scope_of<M: Mode>() -> KeyScope {
        KeyScope::Mode { widget_type: TypeId::of::<M::Widget>(), mode: ModeId::of::<M>() }
    }
}

use registration::ModeRegistration;

inventory::collect!(ModeRegistration);

pub(crate) struct ModeRegistry {
    modes: AHashMap<ModeId, ModeMetadata>,
}

impl ModeRegistry {
    fn from_inventory() -> Self {
        let mut modes = AHashMap::new();
        for registration in inventory::iter::<ModeRegistration> {
            if modes.contains_key(&registration.metadata.id) {
                error!(mode_id = registration.metadata.id.as_str(), "Duplicate mode id registered",);
                continue;
            }
            modes.insert(registration.metadata.id, registration.metadata);
        }
        Self { modes }
    }

    pub fn get(&self, id: ModeId) -> Option<&ModeMetadata> {
        self.modes.get(&id)
    }
}

/// Every mode id two linked modes share.
pub(crate) fn duplicate_modes() -> Vec<ModeId> {
    duplicates(inventory::iter::<ModeRegistration>.into_iter().map(|r| r.metadata.id))
}

/// Every id repeated in `ids`, once each, in id order.
fn duplicates(ids: impl IntoIterator<Item = ModeId>) -> Vec<ModeId> {
    let mut seen = HashSet::new();
    let mut duplicates: Vec<ModeId> = ids.into_iter().filter(|id| !seen.insert(*id)).collect();
    duplicates.sort_by_key(|id| id.as_str());
    duplicates.dedup();
    duplicates
}

static MODE_REGISTRY: OnceLock<ModeRegistry> = OnceLock::new();

pub(crate) fn mode_registry() -> &'static ModeRegistry {
    MODE_REGISTRY.get_or_init(ModeRegistry::from_inventory)
}

fn report_missing_mode(id: ModeId) {
    error!(mode_id = id.as_str(), "ModeId missing registration");
}

/// Registers a [`Mode`] implementation: `impl Mode for M { .. }` then `register_mode!(M);`.
#[macro_export]
macro_rules! register_mode {
    ($mode:ty) => {
        impl $crate::keymap::BindingScope for $mode {}

        impl $crate::__private::ScopeOf for $mode {
            fn key_scope() -> $crate::keymap::KeyScope {
                $crate::__private::scope_of::<$mode>()
            }
        }

        $crate::__private::inventory::submit! {
            $crate::__private::ModeRegistration::new::<$mode>()
        }
    };
}

#[derive(Debug, Clone)]
pub struct ModeStack {
    inner: NonEmpty<ModeId>,
}

impl ModeStack {
    pub fn new(initial: ModeId) -> Self {
        Self { inner: NonEmpty::new(initial) }
    }

    pub fn current(&self) -> ModeId {
        self.inner.head
    }

    /// How many modes lie under the current one.
    pub fn depth(&self) -> usize {
        self.inner.tail.len()
    }

    /// The mode `depth` modes up from the bottom of the stack.
    pub fn at_depth(&self, depth: usize) -> Option<ModeId> {
        match self.depth().checked_sub(depth)? {
            0 => Some(self.inner.head),
            above => self.inner.tail.get(above - 1).copied(),
        }
    }

    pub fn set(&mut self, mode: ModeId) {
        self.inner.head = mode;
        self.inner.tail.clear();
    }

    pub fn push(&mut self, mode: ModeId) {
        self.inner.tail.insert(0, self.inner.head);
        self.inner.head = mode;
    }

    pub fn pop(&mut self) -> Option<ModeId> {
        if self.inner.tail.is_empty() {
            return None;
        }
        let prev = self.inner.tail.remove(0);
        let old = self.inner.head;
        self.inner.head = prev;
        Some(old)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_shared_mode_id_is_reported_once() {
        let [a, b, c] = [ModeId::new("a"), ModeId::new("b"), ModeId::new("c")];

        assert_eq!(duplicates([b, a, b, c, a, b]), [a, b]);
    }
}
