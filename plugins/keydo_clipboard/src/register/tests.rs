use super::*;

#[test]
fn a_yank_ending_on_a_line_break_is_linewise() {
    let mut register = YankRegister::default();

    register.set(vec!["one line\n".to_string()]);
    assert!(register.is_linewise());

    register.set(vec!["a fragment".to_string()]);
    assert!(!register.is_linewise());
}

#[test]
fn a_mixed_yank_is_not_linewise() {
    // Pasting a partial line as if it were a whole one would glue it onto its neighbour.
    let mut register = YankRegister::default();
    register.set(vec!["one line\n".to_string(), "a fragment".to_string()]);

    assert!(!register.is_linewise());
}

#[test]
fn an_empty_register_is_not_linewise() {
    assert!(!YankRegister::default().is_linewise());
    assert!(YankRegister::default().values().is_empty());
}

#[test]
fn every_range_is_kept_apart() {
    let mut register = YankRegister::default();
    register.set(vec!["first".to_string(), "second".to_string()]);

    assert_eq!(register.values(), ["first", "second"]);
}
