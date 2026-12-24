//! What plugins register for core to call, each under a kind, a name and its owning plugin.
//!
//! A request kind asks the owning plugin to do work: core queues an owned request, and the
//! engine hands it to that plugin as `&mut P` once the current handler returns. A render provider
//! is a value core calls synchronously while it lays out or draws; it reads only what plugins
//! published, never its plugin.

use std::any::Any;
use std::any::TypeId;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;
use std::sync::Arc;

use crate::format::FormatReply;
use crate::format::FormatRequest;
use crate::runtime::GlobalRuntime;
use crate::syntax::config::LanguageConfig;
use crate::tui::widget::document::decoration::DecorationProvider;
use crate::tui::widget::document::gutter::GutterRenderer;
use crate::tui::widget::document::layout::LayoutProvider;

#[cfg(test)]
mod tests;

/// A kind core calls by queueing an owned request for the plugin that serves its name.
pub(crate) trait RequestKind: 'static {
    /// What the kind is called in messages, such as `"formatter"`.
    const KIND: &'static str;
    type Request: Send + 'static;
    /// How the plugin answers, later and from any thread.
    type Reply: Send + 'static;
}

/// The formatters plugins serve, which a language names in `editor.format.formatter`.
pub(crate) struct Formatters;

impl RequestKind for Formatters {
    const KIND: &'static str = "formatter";
    type Request = FormatRequest;
    type Reply = FormatReply;
}

/// Every render provider plugins registered, frozen at build.
#[derive(Default)]
pub(crate) struct RenderTables {
    pub(crate) gutters: Providers<dyn GutterRenderer>,
    pub(crate) decorations: Providers<dyn DecorationProvider>,
    pub(crate) layouts: Providers<dyn LayoutProvider>,
}

impl RenderTables {
    /// Moves `more`'s providers after these, for a test engine, without checking their names
    /// against those already here.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn append(&mut self, more: &mut Self) {
        self.gutters.entries.append(&mut more.gutters.entries);
        self.decorations.entries.append(&mut more.decorations.entries);
        self.layouts.entries.append(&mut more.layouts.entries);
    }
}

/// One kind's providers, in the order they were registered: by plugin, then by call.
pub(crate) struct Providers<T: ?Sized> {
    entries: Vec<Provided<T>>,
}

struct Provided<T: ?Sized> {
    name: &'static str,
    owner: &'static str,
    provider: Box<T>,
}

impl<T: ?Sized> Providers<T> {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        self.entries.iter().map(|entry| &*entry.provider)
    }

    /// Adds `owner`'s `provider` under `name`, or returns the plugin that already has the name.
    pub(crate) fn add(
        &mut self,
        name: &'static str,
        owner: &'static str,
        provider: Box<T>,
    ) -> Result<(), &'static str> {
        if let Some(first) = self.entries.iter().find(|entry| entry.name == name) {
            return Err(first.owner);
        }
        self.entries.push(Provided { name, owner, provider });
        Ok(())
    }

    /// Adds `provider` after the others, for a test engine.
    #[cfg(test)]
    pub(crate) fn push(&mut self, provider: Box<T>) {
        self.entries.push(Provided { name: "test", owner: "test", provider });
    }
}

impl<T: ?Sized> Default for Providers<T> {
    fn default() -> Self {
        Self { entries: Vec::new() }
    }
}

/// Whether `name` is lowercase words of a-z, 0-9 and `_`, each starting with a letter, joined by
/// dots: a name config can refer to.
pub(crate) fn is_valid_name(name: &str) -> bool {
    name.split('.').all(|word| {
        let mut chars = word.chars();
        chars.next().is_some_and(|first| first.is_ascii_lowercase())
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    })
}

/// What plugins registered while they set up, checked as they register.
#[derive(Default)]
pub(crate) struct Registry {
    /// The type and name of the plugin serving each request kind and name.
    pub(crate) served: HashMap<TypeId, HashMap<&'static str, (TypeId, &'static str)>>,
    pub(crate) render: RenderTables,
}

impl Registry {
    /// Records that `owner`, by type and name, serves `name`, or returns the name of the plugin
    /// that already does.
    pub(crate) fn serve<K: RequestKind>(
        &mut self,
        name: &'static str,
        owner: (TypeId, &'static str),
    ) -> Result<(), &'static str> {
        match self.served.entry(TypeId::of::<K>()).or_default().entry(name) {
            Entry::Occupied(first) => Err(first.get().1),
            Entry::Vacant(entry) => {
                entry.insert(owner);
                Ok(())
            }
        }
    }

    /// The render providers, to freeze.
    pub(crate) fn into_render(self) -> RenderTables {
        self.render
    }
}

/// A language of `runtime` and the formatter it names that no plugin serves, if there is one.
pub(crate) fn unknown_formatter(
    registry: &Registry,
    runtime: &GlobalRuntime,
) -> Option<(String, String)> {
    let served = registry.served.get(&TypeId::of::<Formatters>());
    let languages = runtime.catalog::<LanguageConfig>()?;
    languages.iter().find_map(|language| {
        let name = language.editor.format.formatter.as_ref()?;
        let unknown = !served.is_some_and(|names| names.contains_key(name.as_str()));
        unknown.then(|| (language.name.clone(), name.clone()))
    })
}

/// A request on its way to the plugin that serves its kind and name.
pub struct AnyRequest {
    pub(crate) kind: TypeId,
    pub(crate) kind_name: &'static str,
    pub(crate) name: Arc<str>,
    pub(crate) payload: Box<dyn Any + Send>,
}

impl AnyRequest {
    pub(crate) fn new<K: RequestKind>(
        name: Arc<str>,
        request: K::Request,
        reply: K::Reply,
    ) -> Self {
        let payload = Box::new((request, reply));
        Self { kind: TypeId::of::<K>(), kind_name: K::KIND, name, payload }
    }

    /// The request and reply, if it is a `K`.
    #[cfg(test)]
    pub(crate) fn into_parts<K: RequestKind>(self) -> Option<(Arc<str>, K::Request, K::Reply)> {
        let payload = self.payload.downcast::<(K::Request, K::Reply)>().ok()?;
        let (request, reply) = *payload;
        Some((self.name, request, reply))
    }
}

impl fmt::Debug for AnyRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AnyRequest({} {:?})", self.kind_name, self.name)
    }
}
