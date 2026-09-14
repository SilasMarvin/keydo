use std::any::TypeId;
use std::sync::OnceLock;

use ahash::AHashMap;
pub use inventory as __inventory;
use nonempty::NonEmpty;
use tracing::error;

use crate::tui::widget::Focusable;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModeId(pub &'static str);

impl std::fmt::Display for ModeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl ModeId {
    pub const fn new(id: &'static str) -> Self {
        Self(id)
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

impl From<&'static str> for ModeId {
    fn from(value: &'static str) -> Self {
        ModeId::new(value)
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
    /// Whether a keystroke that is not a command is text in this mode.
    ///
    /// Insert is the obvious one. A mode layered over insert — a completion list open above
    /// it, taking the few keys it needs and letting the rest through — is another, and it is
    /// the mode's own business to say so rather than the movement engine's to know the list
    /// exists.
    const TYPES_TEXT: bool = false;
    type Widget: Focusable;
}

#[derive(Debug, Clone, Copy)]
pub struct ModeMetadata {
    pub id: ModeId,
    pub title: &'static str,
    pub description: &'static str,
    pub counts: bool,
    pub types_text: bool,
    pub widget_type: TypeId,
}

#[derive(Debug, Clone, Copy)]
pub struct ModeRegistration {
    pub metadata: ModeMetadata,
}

impl ModeRegistration {
    pub const fn new<M: Mode>() -> Self {
        Self {
            metadata: ModeMetadata {
                id: ModeId::new(M::ID),
                title: M::TITLE,
                description: M::DESCRIPTION,
                counts: M::COUNTS,
                types_text: M::TYPES_TEXT,
                widget_type: TypeId::of::<M::Widget>(),
            },
        }
    }
}

__inventory::collect!(ModeRegistration);

pub struct ModeRegistry {
    modes: AHashMap<ModeId, ModeMetadata>,
}

impl ModeRegistry {
    fn from_inventory() -> Self {
        let mut modes = AHashMap::new();
        for registration in __inventory::iter::<ModeRegistration> {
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

    pub fn iter(&self) -> impl Iterator<Item = &ModeMetadata> {
        self.modes.values()
    }
}

/// Whether a keystroke that is not a command is text in `mode`.
///
/// A mode nothing registered is not a typing mode: an unknown mode swallowing every key as
/// text is worse than one that answers none.
pub fn types_text(mode: ModeId) -> bool {
    mode_registry().get(mode).is_some_and(|metadata| metadata.types_text)
}

static MODE_REGISTRY: OnceLock<ModeRegistry> = OnceLock::new();

pub fn mode_registry() -> &'static ModeRegistry {
    MODE_REGISTRY.get_or_init(ModeRegistry::from_inventory)
}

fn report_missing_mode(id: ModeId) {
    error!(mode_id = id.as_str(), "ModeId missing registration");
}

/// Declares a `Mode` implementation and registers its metadata in the global mode registry.
///
/// This macro expands to a normal `impl Mode` block plus an `inventory::submit!` registration.
#[macro_export]
macro_rules! register_mode {
    (
        $mode:ty {
            const ID: $id_ty:ty = $id:expr;
            const TITLE: $title_ty:ty = $title:expr;
            const DESCRIPTION: $desc_ty:ty = $desc:expr;
            $(const COUNTS: $counts_ty:ty = $counts:expr;)?
            $(const TYPES_TEXT: $types_text_ty:ty = $types_text:expr;)?
            type Widget = $widget:ty;
        }
    ) => {
        impl $crate::mode::Mode for $mode {
            const ID: $id_ty = $id;
            const TITLE: $title_ty = $title;
            const DESCRIPTION: $desc_ty = $desc;
            $(const COUNTS: $counts_ty = $counts;)?
            $(const TYPES_TEXT: $types_text_ty = $types_text;)?
            type Widget = $widget;
        }

        $crate::mode::__inventory::submit! {
            $crate::mode::ModeRegistration::new::<$mode>()
        }
    };
}

pub use crate::register_mode;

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
