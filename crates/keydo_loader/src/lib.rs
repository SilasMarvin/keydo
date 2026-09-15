pub mod config;
pub mod grammar;

use std::path::Path;
use std::path::PathBuf;

use keydo_stdx::env::current_working_dir;
use keydo_stdx::path;
use snafu::Snafu;

pub const VERSION_AND_GIT_HASH: &str = match option_env!("KEYDO_VERSION_AND_GIT_HASH") {
    Some(value) => value,
    None => "dev",
};

/// Absolute path to the `runtime/` directory in the keydo source tree this binary
/// was built from, baked in at build time (see `build.rs`). `None` when the build
/// could not locate it (e.g. a vendored source tree without `runtime/`).
pub const SOURCE_RUNTIME_DIR: Option<&str> = option_env!("KEYDO_SOURCE_RUNTIME");

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum KeydoLoaderError {
    #[snafu(transparent)]
    Config { source: config::ConfigError },

    #[snafu(transparent)]
    GrammarRuntime { source: grammar::runtime::GrammarRuntimeError },

    #[cfg(feature = "grammar-tools")]
    #[snafu(transparent)]
    GrammarTools { source: grammar::tools::GrammarToolsError },
}

static RUNTIME_DIRS: once_cell::sync::Lazy<Vec<PathBuf>> =
    once_cell::sync::Lazy::new(prioritize_runtime_dirs);

static CONFIG_FILE: once_cell::sync::OnceCell<PathBuf> = once_cell::sync::OnceCell::new();

static LOG_FILE: once_cell::sync::OnceCell<PathBuf> = once_cell::sync::OnceCell::new();

pub fn initialize_config_file(specified_file: Option<PathBuf>) {
    let config_file = specified_file.unwrap_or_else(default_config_file);
    ensure_parent_dir(&config_file);
    CONFIG_FILE.set(config_file).ok();
}

pub fn initialize_log_file(specified_file: Option<PathBuf>) {
    let log_file = specified_file.unwrap_or_else(default_log_file);
    ensure_parent_dir(&log_file);
    LOG_FILE.set(log_file).ok();
}

/// A list of runtime directories from highest to lowest priority
///
/// The priority is:
///
/// 1. sibling directory to `CARGO_MANIFEST_DIR` (if environment variable is set)
/// 2. subdirectory of user config directory (always included)
/// 3. `KEYDO_RUNTIME` (if environment variable is set)
/// 4. `KEYDO_DEFAULT_RUNTIME` (if environment variable is set *at build time*)
/// 5. subdirectory of path to keydo executable (always included)
///
/// Postcondition: returns at least two paths (they might not exist).
fn prioritize_runtime_dirs() -> Vec<PathBuf> {
    const RT_DIR: &str = "runtime";
    // Adding higher priority first
    let mut rt_dirs = Vec::new();
    if let Ok(dir) = std::env::var("CARGO_MANIFEST_DIR") {
        // this is the directory of the crate being run by cargo, we need the workspace path so we
        // take the parent
        let path = PathBuf::from(dir).parent().unwrap().join(RT_DIR);
        log::debug!("runtime dir: {}", path.to_string_lossy());
        rt_dirs.push(path);
    }

    let cache_rt_dir = config::cache_runtime_dir();
    rt_dirs.push(cache_rt_dir);

    let conf_rt_dir = config::user_runtime_dir();
    rt_dirs.push(conf_rt_dir);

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
    let exe_rt_dir = std::env::current_exe()
        .ok()
        .and_then(|path| dunce::canonicalize(path).ok())
        .and_then(|path| path.parent().map(|path| path.to_path_buf().join(RT_DIR)))
        .unwrap();
    rt_dirs.push(exe_rt_dir);
    rt_dirs
}

/// Runtime directories ordered from highest to lowest priority
///
/// All directories should be checked when looking for files.
///
/// Postcondition: returns at least one path (it might not exist).
pub fn runtime_dirs() -> &'static [PathBuf] {
    &RUNTIME_DIRS
}

/// Find file with path relative to runtime directory
///
/// `rel_path` should be the relative path from within the `runtime/` directory.
/// The valid runtime directories are searched in priority order and the first
/// file found to exist is returned, otherwise None.
fn find_runtime_file(rel_path: &Path) -> Option<PathBuf> {
    RUNTIME_DIRS.iter().find_map(|rt_dir| {
        let path = rt_dir.join(rel_path);
        if path.exists() { Some(path) } else { None }
    })
}

/// Resolve a runtime-relative path to the first existing file across the
/// runtime directories, or `None` if it exists in none of them.
///
/// Unlike [`runtime_file`], this never invents a fallback path, so it is the
/// honest way to ask "is this runtime asset actually reachable?" (e.g. health
/// checks).
pub fn find_existing_runtime_file(rel_path: impl AsRef<Path>) -> Option<PathBuf> {
    find_runtime_file(rel_path.as_ref())
}

/// Find file with path relative to runtime directory
///
/// `rel_path` should be the relative path from within the `runtime/` directory.
/// The valid runtime directories are searched in priority order and the first
/// file found to exist is returned, otherwise the path to the final attempt
/// that failed.
pub fn runtime_file(rel_path: impl AsRef<Path>) -> PathBuf {
    find_runtime_file(rel_path.as_ref())
        .unwrap_or_else(|| RUNTIME_DIRS.last().map(|dir| dir.join(rel_path)).unwrap_or_default())
}

pub fn config_file() -> PathBuf {
    CONFIG_FILE.get().map(|path| path.to_path_buf()).unwrap()
}

pub fn log_file() -> PathBuf {
    LOG_FILE.get().map(|path| path.to_path_buf()).unwrap()
}

pub fn workspace_config_file() -> PathBuf {
    find_workspace().0.join(".keydo").join("config.toml")
}

pub fn lang_config_file() -> PathBuf {
    config::config_dir().join("languages.toml")
}

/// Merge two TOML documents, merging values from `right` onto `left`
///
/// `merge_depth` sets the nesting depth up to which values are merged instead
/// of overridden.
///
/// When a table exists in both `left` and `right`, the merged table consists of
/// all keys in `left`'s table unioned with all keys in `right` with the values
/// of `right` being merged recursively onto values of `left`.
///
/// `crate::merge_toml_values(a, b, 3)` combines, for example:
///
/// b:
/// ```toml
/// [[language]]
/// name = "toml"
/// language-server = { command = "taplo", args = ["lsp", "stdio"] }
/// ```
/// a:
/// ```toml
/// [[language]]
/// language-server = { command = "/usr/bin/taplo" }
/// ```
///
/// into:
/// ```toml
/// [[language]]
/// name = "toml"
/// language-server = { command = "/usr/bin/taplo" }
/// ```
///
/// thus it overrides the third depth-level of b with values of a if they exist,
/// but otherwise merges their values
pub fn merge_toml_values(left: toml::Value, right: toml::Value, merge_depth: usize) -> toml::Value {
    use toml::Value;

    fn get_name(v: &Value) -> Option<&str> {
        v.get("name").and_then(Value::as_str)
    }

    match (left, right) {
        (Value::Array(mut left_items), Value::Array(right_items)) => {
            // Named tables (`[[language]]`) pair up by name and merge; any other array is
            // replaced by the right side.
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

/// Finds the current workspace folder.
/// Used as a ceiling dir for LSP root resolution, the filepicker and potentially as a future
/// filewatching root
///
/// This function starts searching the FS upward from the CWD
/// and returns the first directory that contains either `.git`, `.svn`, `.jj` or `.keydo`.
/// If no workspace was found returns (CWD, true).
/// Otherwise (workspace, false) is returned
pub fn find_workspace() -> (PathBuf, bool) {
    let current_dir = current_working_dir();
    find_workspace_in(current_dir)
}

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

fn default_config_file() -> PathBuf {
    config::config_dir().join("config.toml")
}

fn default_log_file() -> PathBuf {
    config::default_log_path()
}

fn ensure_parent_dir(path: &Path) {
    if let Some(parent) = path.parent()
        && !parent.exists()
    {
        std::fs::create_dir_all(parent).ok();
    }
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

        let merged = merge_toml_values(base, user, 3);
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

    /// `[[language]]` entries pair up by name; a plain list is the right side's answer whole.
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

        let merged = merge_toml_values(base, user, 4);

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

        let merged = merge_toml_values(base, user, 3);
        let languages = merged.get("language").unwrap().as_array().unwrap();
        let rust =
            languages.iter().find(|v| v.get("name").unwrap().as_str().unwrap() == "rust").unwrap();
        assert_eq!(
            rust.get("tooling").unwrap().get("args").unwrap().as_array().unwrap(),
            &vec![Value::String("fmt".into())]
        )
    }
}
