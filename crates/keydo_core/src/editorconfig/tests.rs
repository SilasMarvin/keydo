use std::num::NonZeroU16;
use std::path::Path;

use super::*;

fn properties(path: impl AsRef<Path>, source: &str) -> EditorConfigProperties {
    let path = path.as_ref();
    let ini = source.parse::<Ini>().expect("valid globs");
    let pairs = ini.sections.into_iter().filter(|section| section.glob.is_match(path)).fold(
        Pairs::new(),
        |mut pairs, section| {
            pairs.extend(section.pairs);
            pairs
        },
    );
    EditorConfigProperties::from_pairs(&pairs)
}

fn tab_width(width: u16) -> Option<NonZeroU16> {
    NonZeroU16::new(width)
}

#[test]
fn is_glob_relative_test() {
    assert!(is_glob_relative("subdir/*.c"));
    assert!(!is_glob_relative("*.txt"));
    assert!(!is_glob_relative("[a/b].c"));
    assert!(!is_glob_relative("x[a]y[b/c]"), "the slash is inside the second brackets");
}

#[test]
fn parse_test() {
    let source = r#"
    [*]
    indent_style = space

    [Makefile]
    indent_style = tab

    [docs/**.txt]
    end_of_line = crlf
    "#;

    assert_eq!(
        properties("a.txt", source),
        EditorConfigProperties { indent_style: Some(IndentStyle::Spaces(4)), ..Default::default() }
    );
    assert_eq!(
        properties("pkg/Makefile", source),
        EditorConfigProperties { indent_style: Some(IndentStyle::Tabs), ..Default::default() }
    );
    assert_eq!(
        properties("docs/config/editor.txt", source),
        EditorConfigProperties {
            indent_style: Some(IndentStyle::Spaces(4)),
            line_ending: Some(LineEnding::Crlf),
            ..Default::default()
        }
    );
}

#[test]
fn empty_alternate_brace_group_test() {
    let source = r#"
    [*]
    indent_size = 4

    [*.{nix,yml}{,.foo}]
    indent_size = 2
    "#;

    for path in ["flake.nix", "config.yml", "flake.nix.foo"] {
        assert_eq!(properties(path, source).tab_width, tab_width(2), "{path}");
    }
    assert_eq!(properties("main.rs", source).tab_width, tab_width(4));
}

#[test]
fn indent_size_sets_the_spaces_and_tab_width_overrides_its_tab_width() {
    let source = "[*]\nindent_style = space\nindent_size = 2\ntab_width = 8\n";
    assert_eq!(
        properties("a.rs", source),
        EditorConfigProperties {
            indent_style: Some(IndentStyle::Spaces(2)),
            tab_width: tab_width(8),
            ..Default::default()
        }
    );

    let source = "[*]\nindent_style = space\nindent_size = tab\ntab_width = 3\n";
    assert_eq!(properties("a.rs", source).indent_style, Some(IndentStyle::Spaces(3)));
}

#[test]
fn charset_names_the_encoding_and_utf8_bom_is_left_to_detection() {
    assert_eq!(
        properties("a", "[*]\ncharset = latin1\n").encoding,
        Some(encoding_rs::WINDOWS_1252)
    );
    assert_eq!(properties("a", "[*]\ncharset = UTF-16LE\n").encoding, Some(encoding_rs::UTF_16LE));
    assert_eq!(properties("a", "[*]\ncharset = utf-8-bom\n").encoding, None);
}

#[test]
fn the_closest_file_wins_and_a_root_file_ends_the_search() {
    let dir = tempfile::tempdir().expect("temp dir");
    let outer = dir.path().join("outer");
    let inner = outer.join("inner");
    std::fs::create_dir_all(&inner).expect("create dirs");
    std::fs::write(dir.path().join(".editorconfig"), "[*]\nend_of_line = cr\n").expect("write");
    std::fs::write(
        outer.join(".editorconfig"),
        "root = true\n[*]\nindent_style = tab\nend_of_line = lf\n",
    )
    .expect("write");
    std::fs::write(inner.join(".editorconfig"), "[*.rs]\nindent_style = space\nindent_size = 2\n")
        .expect("write");

    assert_eq!(
        EditorConfigProperties::find(&inner.join("main.rs")),
        EditorConfigProperties {
            indent_style: Some(IndentStyle::Spaces(2)),
            tab_width: tab_width(2),
            line_ending: Some(LineEnding::LF),
            encoding: None,
        },
        "`end_of_line = cr` sits above the root file"
    );
    assert_eq!(
        EditorConfigProperties::find(&inner.join("notes.txt")).indent_style,
        Some(IndentStyle::Tabs)
    );
}

#[test]
fn a_relative_glob_is_relative_to_its_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir_all(dir.path().join("src/lib")).expect("create dirs");
    std::fs::write(
        dir.path().join(".editorconfig"),
        "root = true\n[src/*.rs]\nindent_style = tab\n",
    )
    .expect("write");

    let find = |path: &str| EditorConfigProperties::find(&dir.path().join(path)).indent_style;
    assert_eq!(find("src/main.rs"), Some(IndentStyle::Tabs));
    assert_eq!(find("src/lib/mod.rs"), None, "`*` stops at a separator");
    assert_eq!(find("other/src/main.rs"), None);
}
