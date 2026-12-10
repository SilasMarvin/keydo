use std::sync::Arc;

use super::NoOpMatcher;
use crate::matcher::PickerMatcher;

#[test]
fn snapshot_shares_items_but_keeps_its_captured_length() {
    let item = Arc::new(42);
    let matcher = NoOpMatcher::new(Arc::new(|| {}));
    let injector = matcher.injector();
    injector.push(Arc::clone(&item));
    let snapshot = matcher.snapshot();
    assert_eq!(Arc::strong_count(&item), 2);

    injector.push(Arc::new(43));
    assert_eq!(snapshot.matched_item_count(), 1);
    assert_eq!(snapshot.get_item(0), Some(item));
    assert_eq!(snapshot.get_item(1), None);
    assert_eq!(matcher.snapshot().matched_item_count(), 2);
}

#[test]
fn stale_injectors_cannot_add_to_the_new_query() {
    let mut matcher = NoOpMatcher::new(Arc::new(|| {}));
    let old_injector = matcher.injector();
    old_injector.push(1);
    let new_injector = matcher.restart();
    old_injector.push(2);
    new_injector.push(3);

    let snapshot = matcher.snapshot();
    assert_eq!(snapshot.matched_item_count(), 1);
    assert_eq!(snapshot.get_item(0), Some(3));
}
