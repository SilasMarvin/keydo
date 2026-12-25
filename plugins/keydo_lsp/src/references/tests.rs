use super::*;

fn target(path: &str, line: usize, column: usize) -> Target {
    Target { path: PathBuf::from(path), line, column }
}

fn server(name: &str) -> ServerKey {
    ServerKey { name: name.into(), root: PathBuf::from("/w") }
}

#[test]
fn two_servers_references_keep_their_order_without_repeats() {
    let answers = [
        (server("pyright"), vec![target("/w/a.py", 3, 5), target("/w/b.py", 1, 1)]),
        (server("ruff"), vec![target("/w/b.py", 1, 1), target("/w/c.py", 7, 2)]),
    ];

    assert_eq!(
        merged(&answers),
        [target("/w/a.py", 3, 5), target("/w/b.py", 1, 1), target("/w/c.py", 7, 2)]
    );
}

#[test]
fn two_references_on_one_line_are_both_kept() {
    let answers = [
        (server("pyright"), vec![target("/w/a.py", 3, 5)]),
        (server("ruff"), vec![target("/w/a.py", 3, 12)]),
    ];

    assert_eq!(merged(&answers), [target("/w/a.py", 3, 5), target("/w/a.py", 3, 12)]);
}

#[test]
fn a_row_says_where_the_reference_is() {
    let reference = Reference {
        path: PathBuf::from("/w/src/a.rs"),
        rel: "src/a.rs".into(),
        line: 12,
        column: 5,
    };

    assert_eq!(reference.location(), "src/a.rs:12:5");
    assert_eq!(reference.filter_text(), "src/a.rs:12:5", "filtering reaches the file and line");
}

#[test]
fn references_in_the_same_file_are_gathered_together() {
    let targets = vec![target("/w/a.rs", 9, 1), target("/w/b.rs", 2, 1), target("/w/a.rs", 3, 1)];

    let ordered = ordered(targets);

    assert_eq!(
        ordered
            .iter()
            .map(|target| (target.path.to_str().expect("utf-8"), target.line))
            .collect::<Vec<_>>(),
        [("/w/a.rs", 3), ("/w/a.rs", 9), ("/w/b.rs", 2)],
        "files keep the order they came in, and within a file the order they are read in"
    );
}
