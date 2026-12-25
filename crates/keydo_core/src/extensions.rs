//! Type-indexed plugin state, attachable at any ownership scope.
//!
//! [`Extensions`] is a per-owner, type-keyed store: plugins stash their own state keyed by their
//! own Rust types, so a plugin reads and writes its own types and two plugins never collide on a
//! key. A plugin that wants to expose state to others makes its type `pub`; readers depend on that
//! crate and call [`Extensions::get`] with the shared type — the `TypeId` is the contract.
//!
//! The bag is a *mechanism*, not a single scope. Plugin state has several natural lifetimes, and
//! the bag is co-located on the owner of each: a per-view widget
//! ([`Document`]), the shared per-buffer
//! [`Buffer`], and the per-window [`Window`](crate::window::Window).
//! Co-locating ties the state's lifetime to its owner (it drops when the owner drops). Document
//! and buffer implement [`Extensible`]; a window's bag sits behind a lock, since handlers only
//! ever hold `&Window`.

use std::any::Any;
use std::any::TypeId;
use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::RwLock;
use parking_lot::RwLockReadGuard;
use parking_lot::RwLockWriteGuard;

use crate::buffer::core::Buffer;
use crate::tui::widget::document::Document;

/// A per-owner, type-keyed store of plugin-owned state. See the [module docs](self).
#[derive(Default)]
pub struct Extensions {
    map: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
}

impl Extensions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.map.get(&TypeId::of::<T>()).and_then(|value| value.downcast_ref::<T>())
    }

    pub fn get_mut<T: Any + Send + Sync>(&mut self) -> Option<&mut T> {
        self.map.get_mut(&TypeId::of::<T>()).and_then(|value| value.downcast_mut::<T>())
    }

    pub fn get_or_default<T: Any + Send + Sync + Default>(&mut self) -> &mut T {
        self.map
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::<T>::default())
            .downcast_mut::<T>()
            .expect("entry is keyed by TypeId::of::<T>, so it always holds a T")
    }

    pub fn insert<T: Any + Send + Sync>(&mut self, value: T) -> Option<T> {
        self.map
            .insert(TypeId::of::<T>(), Box::new(value))
            .and_then(|prev| prev.downcast::<T>().ok().map(|boxed| *boxed))
    }

    pub fn remove<T: Any + Send + Sync>(&mut self) -> Option<T> {
        self.map.remove(&TypeId::of::<T>()).and_then(|value| value.downcast::<T>().ok().map(|b| *b))
    }

    pub fn contains<T: Any + Send + Sync>(&self) -> bool {
        self.map.contains_key(&TypeId::of::<T>())
    }
}

impl std::fmt::Debug for Extensions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Values are opaque `dyn Any`; report only how many are stored.
        f.debug_struct("Extensions").field("len", &self.map.len()).finish()
    }
}

mod sealed {
    pub trait Sealed {}
}

impl sealed::Sealed for Document {}
impl sealed::Sealed for Buffer {}

/// An owner that carries an [`Extensions`] bag at its scope. Plugins reach the bag of whichever
/// scope fits their state's lifetime.
pub trait Extensible: sealed::Sealed {
    fn extensions(&self) -> &Extensions;
    fn extensions_mut(&mut self) -> &mut Extensions;
}

/// A read lock on an [`Extensions`] bag.
pub struct ExtensionsRef<'a>(pub(crate) RwLockReadGuard<'a, Extensions>);

impl std::ops::Deref for ExtensionsRef<'_> {
    type Target = Extensions;

    fn deref(&self) -> &Extensions {
        &self.0
    }
}

/// A write lock on an [`Extensions`] bag.
pub struct ExtensionsMut<'a>(pub(crate) RwLockWriteGuard<'a, Extensions>);

impl std::ops::Deref for ExtensionsMut<'_> {
    type Target = Extensions;

    fn deref(&self) -> &Extensions {
        &self.0
    }
}

impl std::ops::DerefMut for ExtensionsMut<'_> {
    fn deref_mut(&mut self) -> &mut Extensions {
        &mut self.0
    }
}

/// The process-wide [`Extensions`] bag.
#[derive(Clone)]
pub struct GlobalExtensions {
    inner: Arc<RwLock<Extensions>>,
}

impl GlobalExtensions {
    pub(crate) fn new() -> Self {
        Self { inner: Arc::new(RwLock::new(Extensions::default())) }
    }

    /// The bag to read, or `None`, logged, while a writer holds it.
    pub fn try_read(&self) -> Option<ExtensionsRef<'_>> {
        let guard = self.inner.try_read().map(ExtensionsRef);
        if guard.is_none() {
            tracing::error!("global extensions are already locked for writing");
        }
        guard
    }

    /// The bag to write, or `None`, logged, while anyone else holds it.
    pub fn try_write(&self) -> Option<ExtensionsMut<'_>> {
        let guard = self.inner.try_write().map(ExtensionsMut);
        if guard.is_none() {
            tracing::error!("global extensions are already locked");
        }
        guard
    }
}

impl std::fmt::Debug for GlobalExtensions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.inner.try_read() {
            Some(extensions) => f.debug_tuple("GlobalExtensions").field(&*extensions).finish(),
            None => f.write_str("GlobalExtensions(<locked>)"),
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[derive(Default, Debug, PartialEq)]
    struct Counter(u32);

    #[derive(Default, Debug, PartialEq)]
    struct Label(String);

    #[test]
    fn distinct_types_do_not_collide() {
        let mut ext = Extensions::new();
        ext.get_or_default::<Counter>().0 += 5;
        ext.get_or_default::<Label>().0.push_str("hi");

        assert_eq!(ext.get::<Counter>(), Some(&Counter(5)));
        assert_eq!(ext.get::<Label>(), Some(&Label("hi".into())));
    }

    #[test]
    fn get_or_default_inserts_then_reuses() {
        let mut ext = Extensions::new();
        assert!(ext.get::<Counter>().is_none());
        ext.get_or_default::<Counter>().0 = 1;
        ext.get_or_default::<Counter>().0 += 1;
        assert_eq!(ext.get::<Counter>(), Some(&Counter(2)));
    }

    #[test]
    fn insert_returns_previous_and_remove_takes_it() {
        let mut ext = Extensions::new();
        assert_eq!(ext.insert(Counter(1)), None);
        assert_eq!(ext.insert(Counter(2)), Some(Counter(1)));
        assert!(ext.contains::<Counter>());
        assert_eq!(ext.remove::<Counter>(), Some(Counter(2)));
        assert!(!ext.contains::<Counter>());
    }
}
