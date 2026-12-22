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

const LEAN: IndentSettings = IndentSettings {
    kind: Some(IndentKind::Spaces),
    indent_width: IndentWidth::new(2),
    tab_width: TabWidth::new(2),
};

fn editor() -> Indentation {
    Indentation::spaces(width(4))
}

fn editorconfig(kind: Option<IndentKind>, indent_width: Option<u8>) -> IndentSources {
    let indent = IndentSettings { kind, indent_width: indent_width.map(width), tab_width: None };
    IndentSources { editorconfig: indent, ..IndentSources::default() }
}

#[test]
fn with_no_source_the_editor_decides() {
    assert_eq!(IndentSources::default().resolve(IndentSettings::default(), editor()), editor());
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
    assert_eq!(sources.resolve(IndentSettings::default(), base), Indentation::spaces(width(3)));
}

#[test]
fn a_width_reads_from_one_to_sixteen() {
    assert_eq!(serde_json::from_str::<IndentWidth>("2").expect("valid"), width(2));
    let err = serde_json::from_str::<TabWidth>("17").unwrap_err().to_string();
    assert!(err.contains("a tab width is 1 to 16 columns, not 17"), "{err}");
}

#[test]
fn an_indent_size_of_tab_without_a_tab_width_takes_the_resolved_one() {
    let mut sources = editorconfig(Some(IndentKind::Spaces), None);
    sources.editorconfig_size_is_tab_width = true;
    let editor = Indentation::spaces(width(4)).with_tab_width(tab(8));
    let python = IndentSettings::from(spaces(4));
    assert_eq!(
        sources.resolve(python, editor),
        Indentation::spaces(width(8)).with_tab_width(tab(8))
    );
    assert_eq!(sources.resolve(LEAN, editor), Indentation::spaces(width(2)).with_tab_width(tab(2)));

    sources.manual = Some(spaces(3));
    assert_eq!(sources.resolve(python, editor).style(), spaces(3), "the buffer's own style wins");
}

#[test]
fn an_indent_size_of_tab_leaves_tabs_alone() {
    let mut sources = editorconfig(Some(IndentKind::Tabs), None);
    sources.editorconfig_size_is_tab_width = true;
    let editor = Indentation::spaces(width(4)).with_tab_width(tab(8));
    let resolved = sources.resolve(IndentSettings::from(spaces(4)), editor);
    assert_eq!(resolved.style(), IndentStyle::Tabs);
}
