use super::*;

fn matches(glob: &str, path: &str) -> bool {
    SectionGlob::new(glob).expect("compiles").is_match(path)
}

#[test]
fn a_glob_without_a_slash_matches_a_file_in_any_directory() {
    assert!(matches("*.rs", "main.rs"));
    assert!(matches("*.rs", "src/deep/main.rs"));
    assert!(!matches("*.rs", "main.rsx"));
    assert!(matches("Makefile", "pkg/Makefile"));
}

#[test]
fn a_glob_with_a_slash_is_anchored_at_its_file() {
    assert!(matches("src/*.rs", "src/main.rs"));
    assert!(!matches("src/*.rs", "other/src/main.rs"));
    assert!(!matches("src/*.rs", "src/lib/mod.rs"), "`*` stops at a separator");
    assert!(matches("/top.rs", "top.rs"));
    assert!(!matches("/top.rs", "sub/top.rs"));
}

#[test]
fn double_stars_cross_separators_anywhere_in_a_component() {
    assert!(matches("docs/**.txt", "docs/a/b/c.txt"));
    assert!(matches("a**.py", "abc.py"));
    assert!(matches("a**.py", "a/b.py"));
    assert!(matches("a**z.c", "a/b/z.c"));
    assert!(matches("src/**/*.rs", "src/main.rs"), "`/**/` can be one separator");
    assert!(matches("src/**/*.rs", "src/a/b/main.rs"));
    assert!(matches("**/foo.c", "foo.c"));
    assert!(matches("**/foo.c", "a/foo.c"));
}

#[test]
fn question_marks_and_brackets_match_one_character() {
    assert!(matches("?.c", "a.c"));
    assert!(!matches("?.c", "ab.c"));
    assert!(matches("[abc].c", "b.c"));
    assert!(!matches("[!abc].c", "b.c"));
    assert!(matches("[a-c].c", "b.c"));
    assert!(matches("x[a]y[b/c]", "xay[b/c]"), "a bracket holding a slash is literal");
    assert!(matches("a[b.rs", "a[b.rs"), "an unclosed bracket is literal");
    assert!(matches("a\\[b].rs", "a[b].rs"), "an escaped bracket is literal");
    for symbol in ["😀", "<", ">", "→", "&", "~"] {
        assert!(matches(&format!("[{symbol}a].c"), &format!("{symbol}.c")), "{symbol} in a class");
    }
}

#[test]
fn braces_choose_between_alternatives_and_ranges() {
    assert!(matches("*.{nix,yml}", "flake.nix"));
    assert!(matches("*.{nix,yml}{,.foo}", "config.yml.foo"));
    assert!(matches("{a,{b,c}}.rs", "c.rs"), "groups nest");
    assert!(matches("{single}.rs", "{single}.rs"), "one alternative is literal");
    assert!(!matches("{single}.rs", "single.rs"));
    assert!(matches("{broken.rs", "{broken.rs"), "an unclosed brace is literal");
    assert!(matches("file{1..3}.txt", "file2.txt"));
    assert!(!matches("file{1..3}.txt", "file4.txt"));
    assert!(!matches("file{1..3}.txt", "file1..3.txt"));
    assert!(matches("{-2..2}", "0"));
    assert!(matches("{3..1}", "2"), "bounds in either order");
    assert!(!matches("{3..120}", "060"), "no leading zeros");
    assert!(matches("{0..5}", "0"));
    assert!(matches("{a,{1..3}}.c", "a.c"), "a range not taken doesn't count");
}

#[test]
fn regex_characters_in_a_glob_are_literal() {
    assert!(matches("a+b(c).rs", "a+b(c).rs"));
    assert!(!matches("a.rs", "abrs"));
}
