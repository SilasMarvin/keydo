//! Scope names such as `keyword.control.import`, interned once per process so a highlight names
//! its scope whatever theme draws it.

use std::collections::HashMap;
use std::sync::LazyLock;

use parking_lot::RwLock;

use crate::syntax::Highlight;

/// One interned scope name. Grammar captures and decorations both name scopes this way, and a
/// theme resolves one to a style as it draws.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScopeId(u32);

#[derive(Default)]
struct Interner {
    ids: HashMap<&'static str, ScopeId>,
    names: Vec<&'static str>,
}

// Scope names are a small, fixed vocabulary, so each is leaked once and lives for the process.
static INTERNER: LazyLock<RwLock<Interner>> = LazyLock::new(RwLock::default);

impl ScopeId {
    /// The id of `name`, the same for every call with the same name.
    pub fn intern(name: &str) -> Self {
        if let Some(id) = INTERNER.read().ids.get(name) {
            return *id;
        }
        let mut interner = INTERNER.write();
        if let Some(id) = interner.ids.get(name) {
            return *id;
        }
        let id = ScopeId(u32::try_from(interner.names.len()).expect("fewer than 2^32 scopes"));
        let name: &'static str = Box::leak(name.into());
        interner.names.push(name);
        interner.ids.insert(name, id);
        id
    }

    pub fn name(self) -> &'static str {
        INTERNER.read().names[self.0 as usize]
    }

    /// Whether this scope is `outer` or a scope beneath it, as `keyword.control` is beneath
    /// `keyword` and `keywords` is not.
    pub fn is_within(self, outer: ScopeId) -> bool {
        if self == outer {
            return true;
        }
        let interner = INTERNER.read();
        let (name, outer) = (interner.names[self.0 as usize], interner.names[outer.0 as usize]);
        name.strip_prefix(outer).is_some_and(|rest| rest.starts_with('.'))
    }

    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }

    /// The highlight a grammar capture of this scope is reported as.
    pub fn highlight(self) -> Highlight {
        Highlight::new(self.0)
    }

    /// The scope a grammar reported `highlight` for, if it names one.
    pub fn of(highlight: Highlight) -> Option<Self> {
        let id = highlight.get();
        ((id as usize) < INTERNER.read().names.len()).then_some(ScopeId(id))
    }
}

impl std::fmt::Debug for ScopeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ScopeId").field(&self.name()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_interns_to_one_id() {
        let id = ScopeId::intern("scope.test.once");

        assert_eq!(ScopeId::intern("scope.test.once"), id);
        assert_eq!(id.name(), "scope.test.once");
        assert_eq!(ScopeId::of(id.highlight()), Some(id));
    }

    #[test]
    fn a_scope_is_within_itself_and_the_scopes_it_extends() {
        let keyword = ScopeId::intern("keyword");

        assert!(keyword.is_within(keyword));
        assert!(ScopeId::intern("keyword.control").is_within(keyword));
        assert!(!ScopeId::intern("keywords").is_within(keyword));
        assert!(!keyword.is_within(ScopeId::intern("keyword.control")));
    }

    #[test]
    fn a_highlight_no_scope_was_interned_as_names_none() {
        assert_eq!(ScopeId::of(Highlight::new(Highlight::MAX - 1)), None);
    }
}
