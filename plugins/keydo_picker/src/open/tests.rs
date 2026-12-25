use super::*;

#[test]
fn the_target_is_a_word_that_may_be_left_out() {
    let target = |args: &[&str]| {
        let args = ["open_selected"].iter().chain(args);
        OpenSelectionArgs::try_parse_from(args).map(|args| args.target).ok()
    };
    assert_eq!(target(&[]), Some(OpenTarget::Current));
    assert_eq!(target(&["current"]), Some(OpenTarget::Current));
    assert_eq!(target(&["new-pane"]), Some(OpenTarget::NewPane));
    assert_eq!(target(&["elsewhere"]), None);
}
