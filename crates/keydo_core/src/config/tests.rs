use super::*;

#[test]
fn a_theme_from_the_environment_falls_back_to_the_default() {
    let theme = ThemeConfig::from_var(Some("nord".into()));

    assert_eq!(theme.name, "nord");
    assert_eq!(theme.fallback, Some(ThemeConfig::default().name));
}

#[test]
fn an_unset_or_empty_theme_variable_is_the_default() {
    assert_eq!(ThemeConfig::from_var(None), ThemeConfig::default());
    assert_eq!(ThemeConfig::from_var(Some("".into())), ThemeConfig::default());
}
