use super::*;
use crate::catalog::Catalog;
use crate::catalog::Catalogs;
use crate::formatting::plumbing::FormatterRegistry;

fn language(name: &str, formatters: Option<&[&str]>) -> LanguageConfig {
    let mut language = LanguageConfig::new(name);
    language.formatters = formatters.map(|names| names.iter().map(|&name| name.into()).collect());
    language
}

fn catalog(languages: impl IntoIterator<Item = LanguageConfig>) -> Catalog<LanguageConfig> {
    let mut catalogs = Catalogs::new();
    let catalog = catalogs.catalog_mut::<LanguageConfig>();
    for language in languages {
        catalog.add(language).expect("new");
    }
    catalog.clone()
}

/// Each of `names` registered as a default for languages starting with `d`.
fn registry(names: &[&str]) -> FormatterRegistry {
    let registry = FormatterRegistry::default();
    for &name in names {
        let index = registry.register(name.into());
        registry.edit(index, |formatter| {
            formatter.default_for = Some(Box::new(|language| language.name().starts_with('d')));
        });
    }
    registry
}

fn names(formatters: &Formatters, language: &LanguageConfig) -> Vec<String> {
    formatters.of(Some(language)).iter().map(|name| name.to_string()).collect()
}

#[test]
fn a_listed_order_is_kept_and_defaults_follow_registration() {
    let listed = language("listed", Some(&["second", "first"]));
    let defaulted = language("defaulted", None);
    let registry = registry(&["first", "second"]);

    let formatters =
        registry.resolve(Some(&catalog([listed.clone(), defaulted.clone()]))).expect("known");

    assert_eq!(names(&formatters, &listed), ["second", "first"]);
    assert_eq!(names(&formatters, &defaulted), ["first", "second"]);
}

#[test]
fn an_empty_list_turns_off_even_the_defaults() {
    let off = language("done", Some(&[]));
    let registry = registry(&["first"]);

    let formatters = registry.resolve(Some(&catalog([off.clone()]))).expect("known");

    assert!(names(&formatters, &off).is_empty());
}

#[test]
fn an_unregistered_name_is_refused() {
    let registry = registry(&["first"]);
    let languages = catalog([language("listed", Some(&["first", "frist"]))]);

    let err = registry.resolve(Some(&languages)).expect_err("unknown");

    assert!(
        matches!(&err, FormattersError::Unknown { language, name } if language == "listed" && name == "frist"),
        "{err:?}"
    );
}

#[test]
fn two_formatters_of_one_name_are_refused() {
    let registry = registry(&["first", "first"]);

    let err = registry.resolve(None).expect_err("duplicate");

    assert!(matches!(&err, FormattersError::Duplicate { name } if name == "first"), "{err:?}");
}

#[test]
fn each_formatter_keeps_its_own_limit() {
    let registry = registry(&["first", "second"]);
    registry.edit(1, |formatter| formatter.max_in_flight = 1);

    let formatters = registry.resolve(None).expect("known");

    assert_eq!(formatters.max_in_flight("first"), DEFAULT_MAX_IN_FLIGHT);
    assert_eq!(formatters.max_in_flight("second"), 1);
}

fn rope(text: &str) -> Rope {
    Rope::from(text)
}

/// `text` as `output` formats it in a buffer of `line_ending`.
fn formatted(text: &str, output: FormatOutput, line_ending: LineEnding) -> String {
    let text = rope(text);
    let changes = output.changes(&text, line_ending).expect("fits");
    let mut formatted = text;
    assert!(Transaction::from(changes).apply(&mut formatted));
    formatted.to_string()
}

#[test]
fn breaks_a_formatter_writes_take_the_buffer_line_ending() {
    let output = FormatOutput::Text(rope("A\nB\nnew\n"));
    assert_eq!(formatted("a\r\nb\r\n", output, LineEnding::Crlf), "A\r\nB\r\nnew\r\n");

    let output = FormatOutput::Text(rope("A\r\nB\r\n"));
    assert_eq!(formatted("a\n", output, LineEnding::LF), "A\nB\n");
}

#[test]
fn a_cr_file_keeps_its_line_endings() {
    let output = FormatOutput::Text(rope("A\nB\nC"));
    assert_eq!(formatted("a\rb\rc", output, LineEnding::CR), "A\rB\rC");
}

#[test]
fn breaks_a_formatter_leaves_alone_keep_their_kind() {
    // Mostly LF, with one CRLF line the formatter's output does not otherwise change.
    let output = FormatOutput::Text(rope("A\nkept\nB\n"));
    assert_eq!(formatted("a\nkept\r\nb\n", output, LineEnding::LF), "A\nkept\r\nB\n");

    let text = rope("a\nkept\r\nb\n");
    let txn = Transaction::change(&text, [(0, 1, Some("A".into()))].into_iter());
    let output = FormatOutput::Changes(txn.changes().clone());
    assert_eq!(formatted("a\nkept\r\nb\n", output, LineEnding::LF), "A\nkept\r\nb\n");
}

#[test]
fn unchanged_output_changes_nothing() {
    let text = rope("a\r\n");
    let changes = FormatOutput::Unchanged.changes(&text, LineEnding::LF).expect("fits");
    assert!(changes.is_empty());
}

#[test]
fn changes_for_another_length_are_refused() {
    let other = rope("abc\n");
    let txn = Transaction::change(&other, [(0, 1, Some("A".into()))].into_iter());
    let refused =
        FormatOutput::Changes(txn.changes().clone()).changes(&rope("ab\n"), LineEnding::LF);
    assert_eq!(refused.expect_err("does not fit"), "its changes do not fit the text");
}
