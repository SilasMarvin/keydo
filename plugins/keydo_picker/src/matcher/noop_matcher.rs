//! A matcher that lists every item pushed to it, in order, whatever the query.

use std::sync::Arc;
use std::sync::Weak;

use parking_lot::Mutex;

use crate::matcher::MatcherInjector;
use crate::matcher::PickerMatcher;
use crate::matcher::PickerSnapshot;

/// What was pushed and not yet listed.
type Pushed<T> = Arc<Mutex<Vec<T>>>;

/// Pushes to a [`NoOpMatcher`] and says there is something to list, until the matcher restarts.
pub struct VecInjector<T> {
    pushed: Weak<Mutex<Vec<T>>>,
    notify: Arc<dyn Fn() + Send + Sync>,
}

impl<T: Send + Sync + 'static> MatcherInjector<T> for VecInjector<T> {
    fn push(&self, entry: T) {
        let Some(pushed) = self.pushed.upgrade() else { return };
        pushed.lock().push(entry);
        (self.notify)();
    }
}

pub struct VecSnapshot<'a, T> {
    items: &'a [T],
}

impl<T: Clone + Send + Sync> PickerSnapshot<T> for VecSnapshot<'_, T> {
    fn matched_item_count(&self) -> usize {
        self.items.len()
    }

    fn get_item(&self, idx: usize) -> Option<T> {
        self.items.get(idx).cloned()
    }
}

/// A list navigator: no filtering and no fuzzy matching.
pub struct NoOpMatcher<T: Send + Sync + 'static> {
    pushed: Pushed<T>,
    /// What a snapshot lists: everything pushed up to the last tick.
    items: Vec<T>,
    notify: Arc<dyn Fn() + Send + Sync>,
}

impl<T: Send + Sync + Clone + 'static> PickerMatcher<T> for NoOpMatcher<T> {
    fn new(notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self { pushed: Pushed::default(), items: Vec::new(), notify }
    }

    fn snapshot(&self) -> Box<dyn PickerSnapshot<T> + '_> {
        Box::new(VecSnapshot { items: &self.items })
    }

    fn tick(&mut self, _timeout_ms: u64) -> bool {
        self.items.append(&mut self.pushed.lock());
        false
    }

    fn restart(&mut self) -> Arc<dyn MatcherInjector<T>> {
        self.items.clear();
        // Dropping the old list cuts off the injectors that push to it.
        self.pushed = Pushed::default();
        self.injector()
    }

    fn injector(&self) -> Arc<dyn MatcherInjector<T>> {
        let pushed = Arc::downgrade(&self.pushed);
        Arc::new(VecInjector { pushed, notify: Arc::clone(&self.notify) })
    }

    fn total_item_count(&self) -> usize {
        self.items.len()
    }

    fn set_query(&mut self, _query: &str) {}
}
