use super::*;

fn parse(argv: &[&str]) -> anyhow::Result<Switch> {
    Switch::parse(&argv.iter().map(|word| word.to_string()).collect::<Vec<_>>())
}

#[test]
fn a_switch_reads_on_off_and_toggle_and_toggles_without_a_word() {
    assert_eq!(parse(&["on"]).ok(), Some(Switch::On));
    assert_eq!(parse(&["true"]).ok(), Some(Switch::On));
    assert_eq!(parse(&["off"]).ok(), Some(Switch::Off));
    assert_eq!(parse(&["false"]).ok(), Some(Switch::Off));
    assert_eq!(parse(&["toggle"]).ok(), Some(Switch::Toggle));
    assert_eq!(parse(&[]).ok(), Some(Switch::Toggle));
    assert!(parse(&["yes"]).is_err());
    assert!(parse(&["on", "off"]).is_err());
}
