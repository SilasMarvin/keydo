use super::*;

#[test]
fn the_unnamed_register_is_the_system_clipboards_once_that_is_written() {
    let yanked = |text: &str| Yanked { values: vec![text.to_owned()], ..Yanked::default() };
    let mut registers = Registers::default();

    registers.yank(None, yanked("old"));
    registers.yank(Some('+'), yanked("new"));

    assert_eq!(registers.get(None), Some(&yanked("new")));
    assert_eq!(registers.get(Some('0')), Some(&yanked("old")));
}
