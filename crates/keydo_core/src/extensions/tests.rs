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
