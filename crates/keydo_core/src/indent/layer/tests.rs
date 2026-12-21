use super::*;

fn width(columns: u8) -> IndentWidth {
    IndentWidth::new(columns).expect("1 to 16")
}

fn tab(columns: u8) -> TabWidth {
    TabWidth::new(columns).expect("1 to 16")
}

fn spaces(columns: u8) -> IndentStyle {
    IndentStyle::Spaces(width(columns))
}

const LEAN: IndentLayer = IndentLayer {
    kind: Some(IndentKind::Spaces),
    indent_width: IndentWidth::new(2),
    tab_width: TabWidth::new(2),
};

fn editor() -> Indentation {
    Indentation::spaces(width(4))
}

fn editorconfig(kind: Option<IndentKind>, indent_width: Option<u8>) -> IndentSources {
    let indent = IndentLayer { kind, indent_width: indent_width.map(width), tab_width: None };
    IndentSources { editorconfig: indent, ..IndentSources::default() }
}

#[test]
fn with_no_source_the_editor_decides() {
    assert_eq!(IndentSources::default().resolve(IndentLayer::default(), editor()), editor());
}

#[test]
fn editorconfig_spaces_without_a_size_keep_the_language_width() {
    let sources = editorconfig(Some(IndentKind::Spaces), None);
    assert_eq!(sources.resolve(LEAN, editor()), Indentation::spaces(width(2)));
}

#[test]
fn editorconfig_size_alone_changes_the_width_of_detected_spaces() {
    let mut sources = editorconfig(None, Some(4));
    sources.detected = Some(spaces(2));
    assert_eq!(sources.resolve(LEAN, editor()).style(), spaces(4));

    let mut sources = editorconfig(Some(IndentKind::Spaces), None);
    sources.detected = Some(spaces(3));
    assert_eq!(sources.resolve(LEAN, editor()).style(), spaces(3), "detection gives the width");
}

#[test]
fn detected_tabs_keep_the_language_tab_width() {
    let sources = IndentSources { detected: Some(IndentStyle::Tabs), ..IndentSources::default() };
    assert_eq!(sources.resolve(LEAN, editor()), Indentation::tabs(tab(2)));
}

#[test]
fn a_manual_style_outranks_everything_but_keeps_the_tab_width() {
    let mut sources = editorconfig(Some(IndentKind::Spaces), Some(8));
    sources.editorconfig.tab_width = Some(tab(8));
    sources.detected = Some(spaces(2));
    sources.manual = Some(IndentStyle::Tabs);
    assert_eq!(sources.resolve(LEAN, editor()), Indentation::tabs(tab(8)));
}

#[test]
fn spaces_without_a_width_over_tabs_take_the_tab_width() {
    let sources = editorconfig(Some(IndentKind::Spaces), None);
    let base = Indentation::tabs(tab(3));
    assert_eq!(sources.resolve(IndentLayer::default(), base), Indentation::spaces(width(3)));
}

#[test]
fn a_language_indent_reads_from_toml() {
    let layer: IndentLayer =
        toml::from_str("style = \"spaces\"\nwidth = 2\ntab_width = 8\n").expect("valid");
    assert_eq!(layer.over(editor()), Indentation::spaces(width(2)).with_tab_width(tab(8)));
    let layer: IndentLayer = toml::from_str("style = \"tabs\"\n").expect("valid");
    assert_eq!(layer.over(editor()), Indentation::tabs(tab(4)));

    for bad in ["width = 0", "width = 17", "tab_width = -1", "style = \"mixed\"", "unit = \"  \""] {
        assert!(toml::from_str::<IndentLayer>(bad).is_err(), "{bad} should not read");
    }
    let err = toml::from_str::<IndentLayer>("width = 0").unwrap_err().to_string();
    assert!(err.contains("an indent width is 1 to 16 columns, not 0"), "{err}");
}
