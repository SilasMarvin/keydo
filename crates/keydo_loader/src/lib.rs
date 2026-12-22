pub mod assets;
pub mod config;
pub mod grammar;

use std::path::Path;
use std::path::PathBuf;
use std::sync::LazyLock;

use keydo_stdx::env::current_working_dir;
use keydo_stdx::path;

static RUNTIME_DIRS: LazyLock<Vec<PathBuf>> = LazyLock::new(prioritize_runtime_dirs);

fn prioritize_runtime_dirs() -> Vec<PathBuf> {
    let mut rt_dirs = vec![config::cache_runtime_dir(), config::user_runtime_dir()];

    if let Ok(dir) = std::env::var("KEYDO_RUNTIME") {
        let dir = path::expand_tilde(Path::new(&dir));
        rt_dirs.push(path::normalize(dir));
    }

    // If this variable is set during build time, it will always be included
    // in the lookup list. This allows downstream packagers to set a fallback
    // directory to a location that is conventional on their distro so that they
    // need not resort to a wrapper script or a global environment variable.
    if let Some(dir) = std::option_env!("KEYDO_DEFAULT_RUNTIME") {
        rt_dirs.push(dir.into());
    }

    // fallback to location of the executable being run
    // canonicalize the path in case the executable is symlinked
    if let Some(exe_rt_dir) = std::env::current_exe()
        .ok()
        .and_then(|path| dunce::canonicalize(path).ok())
        .and_then(|path| path.parent().map(|path| path.to_path_buf().join("runtime")))
    {
        rt_dirs.push(exe_rt_dir);
    }
    rt_dirs
}

/// Filesystem search order for grammar libraries and overrides of bundled text.
pub fn runtime_dirs() -> &'static [PathBuf] {
    &RUNTIME_DIRS
}

fn find_runtime_file(rel_path: &Path) -> Option<PathBuf> {
    RUNTIME_DIRS.iter().find_map(|rt_dir| {
        let path = rt_dir.join(rel_path);
        if path.exists() { Some(path) } else { None }
    })
}

/// Merges `right` over `left`.
///
/// Tables union recursively. An array is the right side's answer whole, except `[[name]]`
/// entries, which pair up by name and merge.
///
/// `merge_depth` caps how far down that reaches; past it the right side replaces outright.
pub fn merge_toml_values(left: toml::Value, right: toml::Value, merge_depth: usize) -> toml::Value {
    use toml::Value;

    fn get_name(v: &Value) -> Option<&str> {
        v.get("name").and_then(Value::as_str)
    }

    match (left, right) {
        (Value::Array(mut left_items), Value::Array(right_items)) => {
            // Named tables pair up by name and merge; any other array is replaced outright.
            let named = |items: &[Value]| items.iter().all(|item| get_name(item).is_some());
            if merge_depth == 0 || !named(&left_items) || !named(&right_items) {
                return Value::Array(right_items);
            }
            left_items.reserve(right_items.len());
            for rvalue in right_items {
                let lvalue = get_name(&rvalue)
                    .and_then(|rname| left_items.iter().position(|v| get_name(v) == Some(rname)))
                    .map(|lpos| left_items.remove(lpos));
                let mvalue = match lvalue {
                    Some(lvalue) => merge_toml_values(lvalue, rvalue, merge_depth - 1),
                    None => rvalue,
                };
                left_items.push(mvalue);
            }
            Value::Array(left_items)
        }
        (Value::Table(mut left_map), Value::Table(right_map)) => {
            if merge_depth > 0 {
                for (rname, rvalue) in right_map {
                    match left_map.remove(&rname) {
                        Some(lvalue) => {
                            let merged_value = merge_toml_values(lvalue, rvalue, merge_depth - 1);
                            left_map.insert(rname, merged_value);
                        }
                        None => {
                            left_map.insert(rname, rvalue);
                        }
                    }
                }
                Value::Table(left_map)
            } else {
                Value::Table(right_map)
            }
        }
        // Catch everything else we didn't handle, and use the right value
        (_, value) => value,
    }
}

/// Searches for a workspace from the current directory.
pub fn find_workspace() -> (PathBuf, bool) {
    let current_dir = current_working_dir();
    find_workspace_in(current_dir)
}

/// Returns the nearest workspace root and whether the search fell back to `dir`.
pub fn find_workspace_in(dir: impl AsRef<Path>) -> (PathBuf, bool) {
    let dir = dir.as_ref();
    for ancestor in dir.ancestors() {
        if ancestor.join(".git").exists()
            || ancestor.join(".svn").exists()
            || ancestor.join(".jj").exists()
            || ancestor.join(".keydo").exists()
        {
            return (canonicalize_workspace_root(ancestor), false);
        }
    }

    (canonicalize_workspace_root(dir), true)
}

fn canonicalize_workspace_root(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod merge_toml_tests {
    use toml::Value;

    use super::merge_toml_values;

    #[test]
    fn language_toml_map_merges() {
        const USER: &str = r#"
        [[language]]
        name = "rust"
        test = "bbb"
        indent = { tab_width = 4, unit = "    ", test = "aaa" }
        "#;

        let base: Value = toml::from_str(
            r#"
            [[language]]
            name = "rust"
            indent = { tab_width = 2, unit = "  " }
            "#,
        )
        .expect("Couldn't parse built-in languages config");
        let user: Value = toml::from_str(USER).unwrap();

        let merged = merge_toml_values(base, user, usize::MAX);
        let languages = merged.get("language").unwrap().as_array().unwrap();
        let rust =
            languages.iter().find(|v| v.get("name").unwrap().as_str().unwrap() == "rust").unwrap();
        let rust_indent = rust.get("indent").unwrap();

        // We changed tab-width and unit in indent so check them if they are the new values
        assert_eq!(rust_indent.get("tab_width").unwrap().as_integer().unwrap(), 4);
        assert_eq!(rust_indent.get("unit").unwrap().as_str().unwrap(), "    ");
        // We added a new keys, so check them
        assert_eq!(rust.get("test").unwrap().as_str().unwrap(), "bbb");
        assert_eq!(rust_indent.get("test").unwrap().as_str().unwrap(), "aaa");
    }

    #[test]
    fn a_list_of_names_merges_and_a_list_of_anything_else_replaces() {
        let base: Value = toml::from_str(
            r#"
            [[language]]
            name = "rust"
            file-types = ["rs", "rs.in"]
            [[language]]
            name = "python"
            "#,
        )
        .unwrap();
        let user: Value =
            toml::from_str("[[language]]\nname = \"rust\"\nfile-types = [\"rs\"]").unwrap();

        let merged = merge_toml_values(base, user, usize::MAX);

        let languages = merged.get("language").unwrap().as_array().unwrap();
        assert_eq!(languages.len(), 2, "python is still there");
        let rust =
            languages.iter().find(|v| v.get("name").unwrap().as_str().unwrap() == "rust").unwrap();
        assert_eq!(
            rust.get("file-types").unwrap().as_array().unwrap(),
            &vec![Value::String("rs".into())],
            "the user's list, not both lists"
        );
    }

    #[test]
    fn language_toml_nested_array_merges() {
        const USER: &str = r#"
        [[language]]
        name = "rust"
        tooling = { args = ["fmt"] }
        "#;

        let base: Value = toml::from_str(
            r#"
            [[language]]
            name = "rust"
            tooling = { command = "cargo", args = ["check"] }
            "#,
        )
        .expect("Couldn't parse built-in languages config");
        let user: Value = toml::from_str(USER).unwrap();

        let merged = merge_toml_values(base, user, usize::MAX);
        let languages = merged.get("language").unwrap().as_array().unwrap();
        let rust =
            languages.iter().find(|v| v.get("name").unwrap().as_str().unwrap() == "rust").unwrap();
        let tooling = rust.get("tooling").unwrap();
        assert_eq!(
            tooling.get("args").unwrap().as_array().unwrap(),
            &vec![Value::String("fmt".into())],
            "the user's list, not both lists"
        );
        assert_eq!(
            tooling.get("command").unwrap().as_str(),
            Some("cargo"),
            "and the key the user did not spell"
        );
    }

    #[test]
    fn a_setting_deep_in_a_server_config_merges_rather_than_replacing_the_table() {
        let base: Value = toml::from_str(
            r#"
            [language-server.rust-analyzer]
            command = "rust-analyzer"
            [language-server.rust-analyzer.config]
            diagnostics.experimental.enable = true
            "#,
        )
        .unwrap();
        let user: Value = toml::from_str(
            r#"
            [language-server.rust-analyzer.config]
            check.command = "clippy"
            "#,
        )
        .unwrap();

        let merged = merge_toml_values(base, user, usize::MAX);

        let server = &merged["language-server"]["rust-analyzer"];
        assert_eq!(server["command"].as_str(), Some("rust-analyzer"));
        assert_eq!(server["config"]["check"]["command"].as_str(), Some("clippy"));
        assert_eq!(
            server["config"]["diagnostics"]["experimental"]["enable"].as_bool(),
            Some(true),
            "the setting it was shipped with"
        );
    }

    #[test]
    fn past_the_depth_the_right_side_replaces() {
        let base: Value =
            toml::from_str("[palette]\nred = \"#ff0000\"\nblue = \"#0000ff\"").unwrap();
        let user: Value = toml::from_str("[palette]\nred = \"#aa0000\"").unwrap();

        let merged = merge_toml_values(base, user, 1);

        let palette = merged["palette"].as_table().unwrap();
        assert_eq!(palette.len(), 1, "the user's table, not both tables");
        assert_eq!(palette["red"].as_str(), Some("#aa0000"));
    }
}
