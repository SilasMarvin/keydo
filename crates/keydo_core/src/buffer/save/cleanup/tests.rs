use std::fs;

use super::*;
use crate::buffer::core::FileLoad;
use crate::catalog::Entry;
use crate::config::EditorConfig;
use crate::editorconfig::EditorConfigProperties;

fn format(trim_trailing_whitespace: bool, insert_final_newline: bool) -> FormatConfig {
    FormatConfig { trim_trailing_whitespace, insert_final_newline, ..FormatConfig::default() }
}

/// `text` after the cleanups, or `None` when they change nothing.
fn cleaned(text: &str, format: FormatConfig, line_ending: LineEnding) -> Option<String> {
    let mut rope = Rope::from_str(text);
    let changes = changes(&rope, &format, line_ending)?;
    assert!(Transaction::from(changes).apply(&mut rope));
    Some(rope.to_string())
}

#[test]
fn trimming_takes_spaces_and_tabs_and_keeps_page_breaks() {
    let trim = format(true, false);
    let text = "a \t\nb\u{0C}\nc\u{a0}\u{2003}\n\u{0C}";
    assert_eq!(
        cleaned(text, trim.clone(), LineEnding::LF).as_deref(),
        Some("a\nb\u{0C}\nc\n\u{0C}")
    );
    assert_eq!(cleaned("  \n \n", trim, LineEnding::LF).as_deref(), Some("\n\n"));
}

#[test]
fn trimming_stops_at_each_line_ending() {
    let trim = format(true, false);
    assert_eq!(
        cleaned("a \r\nb\t\rc \n", trim.clone(), LineEnding::Crlf).as_deref(),
        Some("a\r\nb\rc\n")
    );
    assert_eq!(cleaned("a\r\nb\r\n", trim, LineEnding::Crlf), None, "a CR is a line ending");
}

#[test]
fn trimming_never_joins_a_bare_cr_and_the_next_lf() {
    let trim = format(true, false);
    assert_eq!(cleaned("a\r \nb", trim.clone(), LineEnding::CR), None);
    assert_eq!(cleaned("a\r \r\nb ", trim.clone(), LineEnding::CR).as_deref(), Some("a\r\r\nb"));
    assert_eq!(cleaned("a\n \nb", trim, LineEnding::LF).as_deref(), Some("a\n\nb"));
}

#[test]
fn a_final_line_break_takes_the_buffer_line_ending() {
    let newline = format(false, true);
    assert_eq!(cleaned("a", newline.clone(), LineEnding::Crlf).as_deref(), Some("a\r\n"));
    assert_eq!(cleaned("a  ", newline.clone(), LineEnding::LF).as_deref(), Some("a  \n"));
    assert_eq!(cleaned("a\r", newline.clone(), LineEnding::LF), None);
    assert_eq!(cleaned("", newline, LineEnding::LF), None, "empty text stays empty");
}

#[test]
fn a_last_line_of_whitespace_is_trimmed_without_another_line_break() {
    let both = format(true, true);
    assert_eq!(cleaned("a\n  ", both.clone(), LineEnding::LF).as_deref(), Some("a\n"));
    assert_eq!(cleaned("a \t", both.clone(), LineEnding::LF).as_deref(), Some("a\n"));
    assert_eq!(cleaned("  ", both.clone(), LineEnding::LF).as_deref(), Some(""));
    assert_eq!(cleaned("a\n", both, LineEnding::LF), None);
    assert_eq!(cleaned("a \n", format(false, false), LineEnding::LF), None);
}

#[test]
fn each_setting_comes_from_editorconfig_then_the_language_then_the_editor() {
    let editor = format(true, true);
    let mut language = LanguageConfig::new("test");
    language.editor.format.trim_trailing_whitespace = Some(false);
    let unsaid = WhitespaceProperties::default();

    assert_eq!(resolve(unsaid, None, &editor), editor);
    assert_eq!(resolve(unsaid, Some(&language), &editor), format(false, true));
    let editorconfig = WhitespaceProperties {
        trim_trailing_whitespace: Some(true),
        insert_final_newline: Some(false),
    };
    assert_eq!(resolve(editorconfig, Some(&language), &editor), format(true, false));
}

#[test]
fn bundled_markdown_keeps_trailing_spaces_for_hard_line_breaks() {
    let markdown = LanguageConfig::bundled()
        .into_iter()
        .find(|config| config.name() == "markdown")
        .expect("markdown is bundled");
    assert_eq!(markdown.editor.format.trim_trailing_whitespace, Some(false));
    let resolved = resolve(WhitespaceProperties::default(), Some(&markdown), &format(true, true));
    assert_eq!(resolved, format(false, true));
}

#[test]
fn a_buffer_keeps_what_editorconfig_said_through_reloads_and_moves() {
    let dir = tempfile::tempdir().unwrap();
    let configured = dir.path().join("configured");
    fs::create_dir(&configured).unwrap();
    let config = configured.join(".editorconfig");
    fs::write(&config, "root = true\n[*]\ntrim_trailing_whitespace = true\n").unwrap();
    let path = configured.join("a.txt");
    fs::write(&path, "a").unwrap();
    let editor = EditorConfig::default();

    let mut buffer = Buffer::builder().from_file(path.clone()).build().unwrap();
    assert_eq!(buffer.format_config(&editor), format(true, false));

    fs::write(&config, "root = true\n[*]\ninsert_final_newline = true\n").unwrap();
    buffer.refresh_from_disk(&LanguageRegistry::default()).unwrap();
    assert_eq!(buffer.format_config(&editor), format(false, true));

    let elsewhere = dir.path().join("b.txt");
    let properties = EditorConfigProperties::find(&elsewhere);
    buffer.set_file_source(elsewhere, FileLoad::Complete, &properties);
    assert_eq!(buffer.format_config(&editor), format(false, false));
}
