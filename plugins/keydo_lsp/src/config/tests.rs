use keydo_core::config::ThemeConfig;
use serde_json::json;

use super::*;

fn server(roots: &[&str]) -> ServerConfig {
    let mut server = ServerConfig::new("test", "test");
    server.roots = roots.iter().map(ToString::to_string).collect();
    server
}

fn bundled() -> GlobalRuntime {
    runtime(|_| ()).expect("the bundled servers are valid")
}

fn runtime(edit: impl FnOnce(&mut Catalogs)) -> anyhow::Result<GlobalRuntime> {
    let mut catalogs = Catalogs::new();
    catalogs.catalog_mut::<ServerConfig>();
    edit(&mut catalogs);
    Ok(GlobalRuntime::new(&ThemeConfig::default(), catalogs)?)
}

#[test]
fn bundled_languages_name_their_servers_the_preferred_first() {
    let runtime = bundled();
    let named = |language| -> Vec<_> {
        servers_for(&runtime, language).into_iter().map(|server| server.name).collect()
    };
    assert_eq!(named("rust"), [RUST_ANALYZER]);
    assert_eq!(named("lean"), [LEAN]);
    assert_eq!(named("python"), ["ty", "ruff", "jedi", "pylsp", "zuban"]);
    assert!(named("comment").is_empty());
}

#[test]
fn changing_one_setting_keeps_the_bundled_ones() {
    let runtime = runtime(|catalogs| {
        let server = catalogs.catalog_mut::<ServerConfig>().get_mut(RUST_ANALYZER).unwrap();
        server.settings["check"]["command"] = "clippy".into();
    })
    .unwrap();

    let options = server_named(&runtime, RUST_ANALYZER).settings().unwrap();
    assert_eq!(options["diagnostics"]["experimental"]["enable"], json!(true));
    assert_eq!(options["check"]["command"], json!("clippy"));
}

#[test]
fn a_server_with_no_settings_sends_none() {
    assert!(server(&[]).settings().is_none());
}

#[test]
fn rust_analyzer_is_told_it_has_no_section_so_it_keeps_what_it_started_with() {
    let settings = server_named(&bundled(), RUST_ANALYZER).settings().unwrap();
    assert_eq!(section(&settings, Some("rust-analyzer")), Value::Null);
}

#[test]
fn a_section_is_found_by_its_dotted_name() {
    let settings = json!({ "yaml": { "format": { "enable": false } }, "list": [1] });

    assert_eq!(section(&settings, Some("yaml.format.enable")), json!(false));
    assert_eq!(section(&settings, Some("yaml")), settings["yaml"]);
    for missing in ["yaml.schemas", "yaml.format.enable.deeper", "list.0", "gopls"] {
        assert_eq!(section(&settings, Some(missing)), Value::Null, "{missing}");
    }
    assert_eq!(section(&settings, Some("")), settings);
    assert_eq!(section(&settings, None), settings);
}

#[test]
fn the_shipped_servers_draw_their_own_token_types() {
    let runtime = bundled();
    let rust_analyzer = server_named(&runtime, RUST_ANALYZER).semantic_tokens.names();
    assert!(rust_analyzer.types.contains(&"builtinType".to_string()));
    assert!(rust_analyzer.modifiers.contains(&"injected".to_string()));
    let lean = server_named(&runtime, LEAN).semantic_tokens.names();
    assert!(lean.types.contains(&"leanSorryLike".to_string()));
}

#[test]
fn a_languages_servers_come_in_the_order_it_names_them() {
    let runtime = runtime(|catalogs| {
        catalogs.catalog_mut().add(ServerConfig::new("first", "a")).unwrap();
        let rust = catalogs.catalog_mut::<LanguageConfig>().get_mut("rust").unwrap();
        rust.language_servers.insert(0, "first".into());
    })
    .unwrap();

    let servers = servers_for(&runtime, "rust");
    let names: Vec<_> = servers.iter().map(ServerConfig::name).collect();
    assert_eq!(names, ["first", RUST_ANALYZER]);
}

#[test]
fn a_language_asking_for_an_undefined_server_is_an_error() {
    let result = runtime(|catalogs| {
        catalogs.catalog_mut::<ServerConfig>().remove(LEAN).unwrap();
    });
    let error = format!("{:#}", result.err().expect("lean still asks for it"));
    assert!(error.contains("lean asks for a server that is not defined"), "{error}");
}

#[test]
fn a_token_selector_that_does_not_read_is_an_error() {
    let result = runtime(|catalogs| {
        let server = catalogs.catalog_mut::<ServerConfig>().get_mut(LEAN).unwrap();
        server.semantic_tokens.leave("type.");
    });
    let error = format!("{:#}", result.err().expect("the selector has an empty modifier"));
    assert!(error.contains("lean draws `type.`"), "{error}");
}

fn server_named<'a>(runtime: &'a GlobalRuntime, name: &str) -> &'a ServerConfig {
    super::server(runtime, name).expect("defined")
}

#[test]
fn the_root_is_the_nearest_ancestor_holding_a_marker() {
    let dir = tempfile::tempdir().expect("temp dir");
    let project = dir.path().join("project");
    let deep = project.join("src").join("nested");
    std::fs::create_dir_all(&deep).expect("dirs");
    std::fs::write(project.join("Cargo.toml"), "[package]").expect("marker");

    let config = server(&["Cargo.toml"]);
    let root = config.root_for(&deep.join("a.rs"), dir.path());
    assert_eq!(root, project, "the marker's directory wins over the editor's root");
}

#[test]
fn an_earlier_marker_beats_a_nearer_one() {
    // A cargo workspace: the lockfile is at the root, the member has only a manifest.
    let dir = tempfile::tempdir().expect("temp dir");
    let workspace = dir.path().join("workspace");
    let member = workspace.join("crates").join("member");
    std::fs::create_dir_all(member.join("src")).expect("dirs");
    std::fs::write(workspace.join("Cargo.toml"), "[workspace]").expect("root manifest");
    std::fs::write(workspace.join("Cargo.lock"), "").expect("lockfile");
    std::fs::write(member.join("Cargo.toml"), "[package]").expect("member manifest");

    let config = server(&["Cargo.lock", "Cargo.toml"]);
    assert_eq!(
        config.root_for(&member.join("src").join("lib.rs"), dir.path()),
        workspace,
        "the workspace root wins over the member the file sits in"
    );
}

#[test]
fn a_glob_marks_the_directory_holding_a_name_it_matches() {
    let dir = tempfile::tempdir().expect("temp dir");
    let solution = dir.path().join("solution");
    let project = solution.join("app");
    let deep = project.join("src");
    std::fs::create_dir_all(&deep).expect("dirs");
    std::fs::write(solution.join("Shop.sln"), "").expect("solution");
    std::fs::write(project.join("App.csproj"), "").expect("project");
    let root_for = |roots| server(roots).root_for(&deep.join("a.cs"), dir.path());

    assert_eq!(root_for(&["*.csproj"]), project);
    assert_eq!(root_for(&["*.slnx", "*.{sln,csproj}"]), project, "the nearest either matches");
    assert_eq!(root_for(&["*.sln", "*.csproj"]), solution, "an earlier marker beats a nearer one");
    assert_eq!(root_for(&["*.sln", "App.csproj"]), solution, "whether or not each is a glob");
    assert_eq!(root_for(&["*.fsproj"]), dir.path(), "none matches");
}

#[test]
fn a_marker_with_a_slash_is_a_path_from_the_root() {
    let dir = tempfile::tempdir().expect("temp dir");
    let project = dir.path().join("project");
    std::fs::create_dir_all(project.join("workflow/rules")).expect("dirs");

    let config = server(&["workflow/"]);
    let file = project.join("workflow/rules/a.smk");
    assert_eq!(config.root_for(&file, dir.path()), project);

    std::fs::write(dir.path().join("workflow"), "").expect("a file of that name");
    assert_eq!(config.root_for(&dir.path().join("a.smk"), Path::new("/else")), Path::new("/else"));
}

#[test]
fn a_root_marker_that_can_match_nothing_is_an_error() {
    for marker in ["*.{sln", "src/*.sln"] {
        let result = runtime(|catalogs| {
            catalogs.catalog_mut::<ServerConfig>().get_mut(LEAN).unwrap().roots =
                vec!["lakefile.lean".into(), marker.into()];
        });
        let error = format!("{:#}", result.err().expect("the marker is not usable"));
        assert!(error.contains(&format!("lean has the root marker `{marker}`")), "{error}");
    }
}

#[test]
fn a_crate_outside_the_workspace_keeps_its_own_root() {
    // An excluded crate carries its own lockfile.
    let dir = tempfile::tempdir().expect("temp dir");
    let workspace = dir.path().join("workspace");
    let excluded = workspace.join("plugins").join("thing");
    std::fs::create_dir_all(excluded.join("src")).expect("dirs");
    std::fs::write(workspace.join("Cargo.lock"), "").expect("workspace lockfile");
    std::fs::write(excluded.join("Cargo.lock"), "").expect("own lockfile");
    std::fs::write(excluded.join("Cargo.toml"), "[package]").expect("own manifest");

    let config = server(&["Cargo.lock", "Cargo.toml"]);
    assert_eq!(config.root_for(&excluded.join("src").join("lib.rs"), dir.path()), excluded);
}

#[test]
fn a_file_outside_any_project_falls_back_to_the_editor_root() {
    let dir = tempfile::tempdir().expect("temp dir");
    let config = server(&["Cargo.toml"]);
    assert_eq!(config.root_for(&dir.path().join("loose.rs"), dir.path()), dir.path());
}

#[test]
fn a_server_with_no_markers_takes_the_editor_root_as_is() {
    let config = server(&[]);
    let fallback = Path::new("/work");
    assert_eq!(config.root_for(Path::new("/work/deep/a.rs"), fallback), fallback);
}

#[test]
fn a_package_opens_in_the_monorepo_around_it() {
    let runtime = bundled();
    for (server, outer, inner, file) in [
        ("typescript-language-server", "pnpm-lock.yaml", "package.json", "a.ts"),
        ("ty", "uv.lock", "pyproject.toml", "a.py"),
        ("jdtls", "settings.gradle", "build.gradle", "A.java"),
        ("intelephense", "composer.lock", "composer.json", "a.php"),
        ("gopls", "go.work", "go.mod", "a.go"),
    ] {
        let dir = tempfile::tempdir().expect("temp dir");
        let package = dir.path().join("packages/one");
        std::fs::create_dir_all(&package).expect("dirs");
        std::fs::write(dir.path().join(outer), "").expect("outer marker");
        std::fs::write(package.join(inner), "").expect("inner marker");

        let server = server_named(&runtime, server);
        let root = server.root_for(&package.join(file), Path::new("/elsewhere"));
        assert_eq!(root, dir.path(), "{}", server.name());
    }
}
