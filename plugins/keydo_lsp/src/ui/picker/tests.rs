use super::*;

#[test]
fn a_pane_claims_the_answer_it_was_launched_for_and_nothing_else() {
    let mut parked = Parked::default();
    let first = parked.park("one");
    let second = parked.park("two");

    assert_ne!(first, second, "two questions in the air are two numbers");
    assert_eq!(parked.claim(second), Some("two"));
    assert_eq!(parked.claim(second), None, "claimed once");
    assert_eq!(parked.peek(first), Some(&"one"), "someone else's answer is untouched");
}

#[test]
fn the_oldest_unclaimed_answers_are_dropped() {
    let mut parked = Parked::default();
    let numbers: Vec<u64> = (0..UNCLAIMED_LIMIT + 2).map(|n| parked.park(n)).collect();

    assert_eq!(parked.waiting.len(), UNCLAIMED_LIMIT);
    assert_eq!(parked.claim(numbers[0]), None, "the oldest went first");
    assert_eq!(parked.claim(numbers[1]), None);
    assert_eq!(parked.claim(numbers[2]), Some(2), "the newest are still here");
}

#[test]
fn a_path_outside_the_workspace_keeps_its_whole_name() {
    let root = Path::new("/w");

    assert_eq!(under_root(root, Path::new("/w/src/a.rs")), "src/a.rs");
    assert_eq!(under_root(root, Path::new("/elsewhere/b.rs")), "/elsewhere/b.rs");
}
