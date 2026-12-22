use std::path::Path;

use super::*;

#[test]
fn bundled_assets_match_the_packaged_sources() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime");
    assert!(PATHS.is_sorted());
    assert_eq!(PATHS.len(), TEXT.len());
    for (&path, &text) in PATHS.iter().zip(TEXT) {
        assert!(!text.trim().is_empty(), "{path}");
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), text, "{path}");
    }
    for notice in [
        "queries/lean/LICENSE",
        "queries/python/LICENSE",
        "queries/rust/LICENSE",
        "queries/licenses/tree-sitter-markdown.license",
        "queries/licenses/nvim-treesitter.license",
        "themes/licenses/noctis.license",
    ] {
        assert!(PATHS.contains(&notice), "{notice}");
    }
}

#[test]
fn every_bundled_language_has_highlights_without_a_runtime_dir() {
    let loader = QueryLoader::new(&[]);
    let config = crate::config::default_lang_config();
    for language in config["language"].as_array().unwrap() {
        let name = language["name"].as_str().unwrap();
        let text = loader.read(name, "highlights.scm").unwrap();
        assert!(matches!(text, Some(Cow::Borrowed(_))), "{name}");
    }
    assert!(loader.read("unknown", "highlights.scm").unwrap().is_none());
}

#[test]
fn markdown_injects_the_configured_inline_language() {
    let config = crate::config::default_lang_config();
    let inline = config["language"]
        .as_array()
        .unwrap()
        .iter()
        .find(|lang| lang["scope"].as_str() == Some("source.markdown.inline"))
        .unwrap();
    let name = inline["name"].as_str().unwrap();
    let query = QueryLoader::new(&[]).read("markdown", "injections.scm").unwrap().unwrap();
    let target = format!(r#"(#set! injection.language "{name}")"#);
    assert_eq!(query.matches(&target).count(), 2, "{query}");
}

#[test]
fn a_file_in_the_runtime_directory_list_does_not_hide_bundled_queries() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let query = QueryLoader::new(&[file.path().to_owned()]).read("rust", "highlights.scm").unwrap();
    assert!(matches!(query, Some(Cow::Borrowed(_))));
}

#[test]
fn overrides_apply_per_file_in_directory_order() {
    let temp = tempfile::tempdir().unwrap();
    let dirs = [temp.path().join("first"), temp.path().join("second")];
    let path = "queries/rust/highlights.scm";
    for dir in &dirs {
        fs::create_dir_all(dir.join("queries/rust")).unwrap();
    }
    fs::write(dirs[0].join(path), "").unwrap();
    fs::write(dirs[1].join(path), "custom").unwrap();
    let loader = QueryLoader::new(&dirs);
    let read = || loader.read("rust", "highlights.scm").unwrap().unwrap();

    assert_eq!(read(), "");
    assert!(matches!(loader.read("rust", "locals.scm").unwrap(), Some(Cow::Borrowed(_))));
    fs::remove_file(dirs[0].join(path)).unwrap();
    assert_eq!(read(), "custom");
    fs::remove_file(dirs[1].join(path)).unwrap();
    assert!(matches!(read(), Cow::Borrowed(_)));
}

#[test]
fn unreadable_overrides_are_reported() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("queries/rust");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("highlights.scm"), [0xff]).unwrap();
    let err =
        QueryLoader::new(&[temp.path().to_owned()]).read("rust", "highlights.scm").unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
}
