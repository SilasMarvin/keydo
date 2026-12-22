use std::path::Path;

use super::*;

fn properties(path: &str, source: &str) -> EditorConfigProperties {
    let ini = Ini::parse(source, Path::new(".editorconfig"));
    let matching =
        |section: &Section| section.glob.as_ref().is_some_and(|glob| glob.is_match(path));
    let pairs =
        ini.sections.into_iter().filter(matching).fold(Pairs::new(), |mut pairs, section| {
            pairs.extend(section.pairs);
            pairs
        });
    EditorConfigProperties::from_pairs(&pairs)
}

fn settings(kind: Option<IndentKind>, width: Option<u8>, tab: Option<u8>) -> IndentSettings {
    IndentSettings {
        kind,
        indent_width: width.map(|width| IndentWidth::new(width).expect("1 to 16")),
        tab_width: tab.map(|tab| TabWidth::new(tab).expect("1 to 16")),
    }
}

fn indent(path: &str, source: &str) -> IndentSettings {
    properties(path, source).indent
}

const SPACES: Option<IndentKind> = Some(IndentKind::Spaces);
const TABS: Option<IndentKind> = Some(IndentKind::Tabs);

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
        EditorConfigProperties { indent: settings(SPACES, None, None), ..Default::default() }
    );
    assert_eq!(
        properties("pkg/Makefile", source),
        EditorConfigProperties { indent: settings(TABS, None, None), ..Default::default() }
    );
    assert_eq!(
        properties("docs/config/editor.txt", source),
        EditorConfigProperties {
            indent: settings(SPACES, None, None),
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
        assert_eq!(indent(path, source), settings(None, Some(2), Some(2)), "{path}");
    }
    assert_eq!(indent("main.rs", source), settings(None, Some(4), Some(4)));
}

#[test]
fn style_size_and_tab_width_are_read_apart() {
    let source = "[*]\nindent_style = space\nindent_size = 2\ntab_width = 8\n";
    assert_eq!(indent("a.rs", source), settings(SPACES, Some(2), Some(8)));
    let source = "[*]\nindent_style = space\nindent_size = tab\ntab_width = 3\n";
    assert_eq!(indent("a.rs", source), settings(SPACES, Some(3), Some(3)));
    let tab_sized = properties("a.rs", "[*]\nindent_size = tab\n");
    assert_eq!(tab_sized.indent, settings(None, None, None), "no width of its own");
    assert!(tab_sized.indent_size_is_tab_width, "but as wide as a tab, wherever that comes from");
    assert!(!properties("a.rs", source).indent_size_is_tab_width);
}

#[test]
fn a_style_without_a_size_leaves_the_width_to_other_sources() {
    assert_eq!(indent("a.lean", "[*]\nindent_style = space\n"), settings(SPACES, None, None));
}

#[test]
fn widths_outside_one_to_sixteen_are_ignored() {
    for source in ["[*]\ntab_width = 0\n", "[*]\ntab_width = 40\n", "[*]\nindent_size = 17\n"] {
        assert_eq!(indent("a", source), IndentSettings::default(), "{source}");
    }
}

#[test]
fn unset_drops_an_inherited_value() {
    let source = "[*]\nindent_style = tab\n[*.rs]\nindent_style = unset\n";
    assert_eq!(indent("a.rs", source), IndentSettings::default());
}

#[test]
fn a_leading_slash_anchors_and_an_unclosed_bracket_is_literal() {
    let source = "[/top.rs]\nindent_style = tab\n[a[b.rs]\nindent_style = space\n";
    assert_eq!(indent("top.rs", source), settings(TABS, None, None));
    assert_eq!(indent("sub/top.rs", source), IndentSettings::default());
    assert_eq!(indent("a[b.rs", source), settings(SPACES, None, None));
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
            indent: settings(SPACES, Some(2), Some(2)),
            line_ending: Some(LineEnding::LF),
            ..EditorConfigProperties::default()
        },
        "`end_of_line = cr` sits above the root file"
    );
    assert_eq!(
        EditorConfigProperties::find(&inner.join("notes.txt")).indent,
        settings(TABS, None, None)
    );
}

#[test]
fn a_bad_section_leaves_the_rest_of_its_file_and_its_root() {
    let dir = tempfile::tempdir().expect("temp dir");
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("create dirs");
    std::fs::write(dir.path().join(".editorconfig"), "[*]\nindent_style = tab\n").expect("write");
    std::fs::write(
        project.join(".editorconfig"),
        "root = true\n[*]\nindent_style = space\nindent_size = 2\n[{broken]\nindent_size = 8\n",
    )
    .expect("write");

    let indent = EditorConfigProperties::find(&project.join("a.rs")).indent;
    assert_eq!(indent, settings(SPACES, Some(2), Some(2)), "the parent file stays out");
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

    let find = |path: &str| EditorConfigProperties::find(&dir.path().join(path)).indent.kind;
    assert_eq!(find("src/main.rs"), TABS);
    assert_eq!(find("src/lib/mod.rs"), None, "`*` stops at a separator");
    assert_eq!(find("other/src/main.rs"), None);
}

#[test]
fn a_byte_order_mark_does_not_hide_the_first_key_or_section() {
    let ini = Ini::parse("\u{feff}root = true\n", Path::new(".editorconfig"));
    assert_eq!(ini.pairs.get("root").map(AsRef::as_ref), Some("true"));
    assert_eq!(indent("a.rs", "\u{feff}[*]\nindent_style = tab\n"), settings(TABS, None, None));
}

#[test]
fn a_section_header_ends_at_its_last_bracket() {
    let source = "[*.py]\nindent_style = space\n[Makefile] # make\nindent_style = tab\n";
    assert_eq!(indent("a.py", source), settings(SPACES, None, None));
    assert_eq!(indent("Makefile", source), settings(TABS, None, None));
    let source = "[*.py]\nindent_style = space\n[*.rs\nindent_style = tab\n";
    assert_eq!(indent("a.py", source), settings(SPACES, None, None), "an unclosed header");
}

#[test]
fn a_slash_after_an_unclosed_bracket_makes_a_glob_relative() {
    assert!(is_glob_relative("a[b/c"));
    assert!(!is_glob_relative("a[b]c"));
}

#[test]
fn whitespace_flags_read_true_false_and_leave_anything_else_unsaid() {
    let source = "[*]\ntrim_trailing_whitespace = TRUE\ninsert_final_newline = false\n";
    let whitespace = properties("a.rs", source).whitespace;
    assert_eq!(whitespace.trim_trailing_whitespace, Some(true));
    assert_eq!(whitespace.insert_final_newline, Some(false));
    let unset = "[*]\ntrim_trailing_whitespace = unset\ninsert_final_newline = yes\n";
    assert_eq!(properties("a.rs", unset).whitespace, WhitespaceProperties::default());
}
