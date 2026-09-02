use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::channel;
use std::time::SystemTime;

use serde::Deserialize;
use serde::Serialize;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;
use snafu::location;
use tempfile::TempPath;

use super::DYLIB_EXTENSION;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum GrammarToolsError {
    #[snafu(display("Failed to load languages configuration"))]
    Config {
        #[snafu(source(from(crate::config::ConfigError, Box::new)))]
        source: Box<crate::config::ConfigError>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to decode languages configuration"))]
    ConfigDecode {
        #[snafu(source(from(toml::de::Error, Box::new)))]
        source: Box<toml::de::Error>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Git is not available"))]
    GitUnavailable {
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to create grammar directory {path:?}"))]
    CreateGrammarDir {
        path: PathBuf,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to execute git command: {command}"))]
    GitCommandSpawn {
        command: String,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Git command failed: {command}"))]
    GitCommandFailed {
        command: String,
        stdout: String,
        stderr: String,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display(
        "Failed to read grammar directory {path:?}. Did you use 'kdc --grammar --fetch'?"
    ))]
    ReadGrammarDir {
        path: PathBuf,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Directory {path:?} is empty. Did you use 'kdc --grammar --fetch'?"))]
    EmptyGrammarDir {
        path: PathBuf,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to execute {compiler} compiler"))]
    CompilerSpawn {
        compiler: &'static str,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Parser compilation failed during {stage}"))]
    CompilerFailed {
        stage: &'static str,
        stdout: String,
        stderr: String,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to read file metadata for {path:?}"))]
    Metadata {
        path: PathBuf,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to read modified time for {path:?}"))]
    ModifiedTime {
        path: PathBuf,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("{count} grammars failed to {action}"))]
    BatchFailures {
        action: &'static str,
        count: usize,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to create temporary path guard for {path:?}"))]
    TempPathGuard {
        path: PathBuf,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to inspect grammar source at {path:?} ({which}): {source}"))]
    InspectSource {
        path: PathBuf,
        which: &'static str,
        #[snafu(source(from(GrammarToolsError, Box::new)))]
        source: Box<GrammarToolsError>,
        #[snafu(implicit)]
        location: Location,
    },
}

type Result<T> = std::result::Result<T, GrammarToolsError>;

#[derive(Debug, Serialize, Deserialize)]
struct Configuration {
    #[serde(rename = "use-grammars")]
    pub grammar_selection: Option<GrammarSelection>,
    pub grammar: Vec<GrammarConfiguration>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", untagged)]
pub enum GrammarSelection {
    Only { only: HashSet<String> },
    Except { except: HashSet<String> },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrammarConfiguration {
    #[serde(rename = "name")]
    pub grammar_id: String,
    pub source: GrammarSource,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", untagged)]
pub enum GrammarSource {
    Local {
        path: String,
    },
    Git {
        #[serde(rename = "git")]
        remote: String,
        #[serde(rename = "rev")]
        revision: String,
        subpath: Option<String>,
    },
}

const BUILD_TARGET: &str = env!("BUILD_TARGET");
const REMOTE_NAME: &str = "origin";

fn ensure_git_is_available() -> Result<()> {
    keydo_stdx::env::which("git").context(GitUnavailableSnafu)?;
    Ok(())
}

pub fn fetch_grammars() -> Result<()> {
    ensure_git_is_available()?;

    // We do not need to fetch local grammars.
    let mut grammars = get_grammar_configs()?;
    grammars.retain(|grammar| !matches!(grammar.source, GrammarSource::Local { .. }));

    println!("Fetching {} grammars", grammars.len());
    let results = run_parallel(grammars, fetch_grammar);

    let mut errors = Vec::new();
    let mut git_updated = Vec::new();
    let mut git_up_to_date = 0;
    let mut non_git = Vec::new();

    for (grammar_id, res) in results {
        match res {
            Ok(FetchStatus::GitUpToDate) => git_up_to_date += 1,
            Ok(FetchStatus::GitUpdated { revision }) => git_updated.push((grammar_id, revision)),
            Ok(FetchStatus::NonGit) => non_git.push(grammar_id),
            Err(e) => errors.push((grammar_id, e)),
        }
    }

    non_git.sort_unstable();
    git_updated.sort_unstable_by(|a, b| a.0.cmp(&b.0));

    if git_up_to_date != 0 {
        println!("{} up to date git grammars", git_up_to_date);
    }

    if !non_git.is_empty() {
        println!("{} non git grammars", non_git.len());
        println!("\t{:?}", non_git);
    }

    if !git_updated.is_empty() {
        println!("{} updated grammars", git_updated.len());
        // We checked the vec is not empty, unwrapping will not panic
        let longest_id = git_updated.iter().map(|x| x.0.len()).max().unwrap();
        for (id, rev) in git_updated {
            println!("\t{id:width$} now on {rev}", id = id, width = longest_id, rev = rev);
        }
    }

    if !errors.is_empty() {
        let len = errors.len();
        for (i, (grammar, error)) in errors.into_iter().enumerate() {
            println!("Failure {}/{len}: {grammar} {error}", i + 1);
        }
        return Err(GrammarToolsError::BatchFailures {
            action: "fetch",
            count: len,
            location: location!(),
        });
    }

    Ok(())
}

pub fn build_grammars() -> Result<()> {
    ensure_git_is_available()?;

    let grammars = get_grammar_configs()?;
    println!("Building {} grammars", grammars.len());
    let results = run_parallel(grammars, build_grammar);

    let mut errors = Vec::new();
    let mut already_built = 0;
    let mut built = Vec::new();

    for (grammar_id, res) in results {
        match res {
            Ok(BuildStatus::AlreadyBuilt) => already_built += 1,
            Ok(BuildStatus::Built) => built.push(grammar_id),
            Err(e) => errors.push((grammar_id, e)),
        }
    }

    built.sort_unstable();

    if already_built != 0 {
        println!("{} grammars already built", already_built);
    }

    if !built.is_empty() {
        println!("{} grammars built now", built.len());
        println!("\t{:?}", built);
    }

    if !errors.is_empty() {
        let len = errors.len();
        for (i, (grammar_id, error)) in errors.into_iter().enumerate() {
            println!("Failure {}/{len}: {grammar_id} {error}", i + 1);
        }
        return Err(GrammarToolsError::BatchFailures {
            action: "build",
            count: len,
            location: location!(),
        });
    }

    Ok(())
}

/// Returns the configured grammar list, honoring any `use-grammars` filter
/// declared in `languages.toml`. Each entry is the typed
/// [`GrammarConfiguration`] with its source already deserialized.
pub fn get_grammar_configs() -> Result<Vec<GrammarConfiguration>> {
    let config: Configuration = crate::config::user_lang_config()
        .context(ConfigSnafu)?
        .try_into()
        .context(ConfigDecodeSnafu)?;

    let grammars = match config.grammar_selection {
        Some(GrammarSelection::Only { only: selections }) => config
            .grammar
            .into_iter()
            .filter(|grammar| selections.contains(&grammar.grammar_id))
            .collect(),
        Some(GrammarSelection::Except { except: rejections }) => config
            .grammar
            .into_iter()
            .filter(|grammar| !rejections.contains(&grammar.grammar_id))
            .collect(),
        None => config.grammar,
    };

    Ok(grammars)
}

pub fn get_grammar_names() -> Result<Option<HashSet<String>>> {
    let config: Configuration = crate::config::user_lang_config()
        .context(ConfigSnafu)?
        .try_into()
        .context(ConfigDecodeSnafu)?;

    let grammars = match config.grammar_selection {
        Some(GrammarSelection::Only { only: selections }) => Some(selections),
        Some(GrammarSelection::Except { except: rejections }) => Some(
            config
                .grammar
                .into_iter()
                .map(|grammar| grammar.grammar_id)
                .filter(|id| !rejections.contains(id))
                .collect(),
        ),
        None => None,
    };

    Ok(grammars)
}

fn run_parallel<F, Res>(grammars: Vec<GrammarConfiguration>, job: F) -> Vec<(String, Result<Res>)>
where
    F: Fn(GrammarConfiguration) -> Result<Res> + Send + 'static + Clone,
    Res: Send + 'static,
{
    let pool = threadpool::Builder::new().build();
    let (tx, rx) = channel();

    for grammar in grammars {
        let tx = tx.clone();
        let job = job.clone();

        pool.execute(move || {
            // Ignore any SendErrors, if any job in another thread has encountered an
            // error the Receiver will be closed causing this send to fail.
            let _ = tx.send((grammar.grammar_id.clone(), job(grammar)));
        });
    }

    drop(tx);

    rx.iter().collect()
}

/// Resolved status of a configured grammar's source on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceStatus {
    /// No `[[grammar]]` is configured for this name.
    NotConfigured,
    /// The grammar source directory does not exist on disk.
    Missing,
    /// The cached git source is on the configured remote and revision.
    Fetched { revision: String, remote: String },
    /// The source directory exists but is on the wrong revision, remote, or
    /// not a git checkout at all.
    Stale { detail: String },
    /// A local grammar whose `path` does not exist.
    LocalMissing { path: PathBuf },
    /// A local grammar whose `path` is present.
    Local { path: PathBuf },
}

impl SourceStatus {
    pub fn label(&self) -> &'static str {
        match self {
            SourceStatus::NotConfigured => "NONE",
            SourceStatus::Missing => "MISSING",
            SourceStatus::Fetched { .. } => "FETCHED",
            SourceStatus::Stale { .. } => "STALE",
            SourceStatus::LocalMissing { .. } => "MISSING",
            SourceStatus::Local { .. } => "LOCAL",
        }
    }

    /// True when the parser cannot be loaded yet because the source is
    /// missing or out of sync with the configuration.
    pub fn is_actionable(&self) -> bool {
        matches!(
            self,
            SourceStatus::Missing | SourceStatus::Stale { .. } | SourceStatus::LocalMissing { .. }
        )
    }
}

/// Resolves to where the source for `grammar` lives on disk.
pub fn grammar_source_dir(grammar: &GrammarConfiguration) -> PathBuf {
    match &grammar.source {
        GrammarSource::Local { path } => PathBuf::from(path),
        GrammarSource::Git { .. } => crate::config::cache_runtime_dir()
            .join("grammars")
            .join("sources")
            .join(&grammar.grammar_id),
    }
}

/// Inspects the on-disk source for `grammar` without mutating it.
pub fn inspect_source(
    grammar: &GrammarConfiguration,
) -> std::result::Result<SourceStatus, GrammarToolsError> {
    match &grammar.source {
        GrammarSource::Local { path } => {
            let path = PathBuf::from(path);
            if path.exists() {
                Ok(SourceStatus::Local { path })
            } else {
                Ok(SourceStatus::LocalMissing { path })
            }
        }
        GrammarSource::Git { remote, revision, .. } => {
            let dir = grammar_source_dir(grammar);
            if !dir.exists() {
                return Ok(SourceStatus::Missing);
            }
            let current_rev = git(&dir, ["rev-parse", "HEAD"])
                .context(InspectSourceSnafu { path: dir.clone(), which: "rev-parse HEAD" })?;
            let current_remote =
                git(&dir, ["remote", "get-url", REMOTE_NAME]).context(InspectSourceSnafu {
                    path: dir.clone(),
                    which: "remote get-url origin",
                })?;
            // Resolve the configured `revision` to the same SHA `HEAD` would
            // resolve to. Without this, a configured branch name (or anything
            // else non-SHA) would compare unequal to the SHA that
            // `fetch_grammar` checks out.
            let target_rev = git(&dir, ["rev-parse", "--verify", revision.as_str()]).context(
                InspectSourceSnafu { path: dir.clone(), which: "rev-parse --verify <revision>" },
            )?;

            if current_rev != target_rev {
                Ok(SourceStatus::Stale {
                    detail: format!(
                        "on {current_rev}, expected {revision} ({target_rev}); run `kdc --grammar --fetch`"
                    ),
                })
            } else if canonical_remote(&current_remote) != canonical_remote(remote) {
                Ok(SourceStatus::Stale {
                    detail: format!(
                        "remote is {current_remote}, expected {remote}; run `kdc --grammar --fetch`"
                    ),
                })
            } else {
                Ok(SourceStatus::Fetched { revision: target_rev, remote: current_remote })
            }
        }
    }
}

enum FetchStatus {
    GitUpToDate,
    GitUpdated { revision: String },
    NonGit,
}

fn fetch_grammar(grammar: GrammarConfiguration) -> Result<FetchStatus> {
    let grammar_dir = grammar_source_dir(&grammar);
    if let GrammarSource::Git { remote, revision, .. } = &grammar.source {
        fs::create_dir_all(&grammar_dir)
            .context(CreateGrammarDirSnafu { path: grammar_dir.clone() })?;

        if !grammar_dir.join(".git").exists() {
            git(&grammar_dir, ["init"])?;
        }

        if get_remote_url(&grammar_dir).as_ref() != Some(remote) {
            set_remote(&grammar_dir, remote)?;
        }

        if get_revision(&grammar_dir).as_ref() != Some(revision) {
            git(&grammar_dir, ["fetch", "--depth", "1", REMOTE_NAME, revision.as_str()])?;
            git(&grammar_dir, ["checkout", revision.as_str()])?;

            Ok(FetchStatus::GitUpdated { revision: revision.to_string() })
        } else {
            Ok(FetchStatus::GitUpToDate)
        }
    } else {
        Ok(FetchStatus::NonGit)
    }
}

fn set_remote(repository_dir: &Path, remote_url: &str) -> Result<String> {
    git(repository_dir, ["remote", "set-url", REMOTE_NAME, remote_url])
        .or_else(|_| git(repository_dir, ["remote", "add", REMOTE_NAME, remote_url]))
}

fn get_remote_url(repository_dir: &Path) -> Option<String> {
    git(repository_dir, ["remote", "get-url", REMOTE_NAME]).ok()
}

fn get_revision(repository_dir: &Path) -> Option<String> {
    git(repository_dir, ["rev-parse", "HEAD"]).ok()
}

/// Strips scheme/userinfo differences so `https://github.com/X/Y` and
/// `ssh://git@github.com/X/Y` compare equal. git itself silently rewrites
/// one to the other when the user's `url.*.insteadOf` config says so, so
/// equality on the original strings is not what we want.
fn canonical_remote(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let without_user = trimmed
        .strip_prefix("ssh://git@")
        .or_else(|| trimmed.strip_prefix("git@"))
        .unwrap_or(trimmed);
    without_user
        .strip_prefix("https://")
        .or_else(|| without_user.strip_prefix("http://"))
        .or_else(|| without_user.strip_prefix("ssh://"))
        .unwrap_or(without_user)
        .to_string()
}

fn git<I, S>(repository_dir: &Path, args: I) -> Result<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let args: Vec<OsString> = args.into_iter().map(|arg| arg.as_ref().to_os_string()).collect();
    let command = format_command("git", &args);
    let output = Command::new("git")
        .args(&args)
        .current_dir(repository_dir)
        .output()
        .context(GitCommandSpawnSnafu { command: command.clone() })?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim_end().to_owned())
    } else {
        Err(GrammarToolsError::GitCommandFailed {
            command,
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            location: location!(),
        })
    }
}

fn format_command(program: &str, args: &[OsString]) -> String {
    let mut rendered = String::from(program);
    for arg in args {
        rendered.push(' ');
        rendered.push_str(&arg.to_string_lossy());
    }
    rendered
}

enum BuildStatus {
    AlreadyBuilt,
    Built,
}

fn build_grammar(grammar: GrammarConfiguration) -> Result<BuildStatus> {
    let grammar_dir = grammar_source_dir(&grammar);

    let grammar_dir_entries =
        grammar_dir.read_dir().context(ReadGrammarDirSnafu { path: grammar_dir.clone() })?;

    ensure!(grammar_dir_entries.count() != 0, EmptyGrammarDirSnafu { path: grammar_dir.clone() });

    let path = match &grammar.source {
        GrammarSource::Git { subpath: Some(subpath), .. } => grammar_dir.join(subpath),
        _ => grammar_dir,
    }
    .join("src");

    build_tree_sitter_library(&path, grammar)
}

fn build_tree_sitter_library(
    src_path: &Path,
    grammar: GrammarConfiguration,
) -> Result<BuildStatus> {
    let header_path = src_path;
    let parser_path = src_path.join("parser.c");
    let mut scanner_path = src_path.join("scanner.c");

    let scanner_path = if scanner_path.exists() {
        Some(scanner_path)
    } else {
        scanner_path.set_extension("cc");
        if scanner_path.exists() { Some(scanner_path) } else { None }
    };
    let parser_lib_path = crate::config::cache_runtime_dir().join("grammars");
    let mut library_path = parser_lib_path.join(&grammar.grammar_id);
    library_path.set_extension(DYLIB_EXTENSION);

    // if we are running inside a buildscript emit cargo metadata
    // to detect if we are running from a buildscript check some env variables
    // that cargo only sets for build scripts
    if std::env::var("OUT_DIR").is_ok() && std::env::var("CARGO").is_ok() {
        if let Some(scanner_path) = scanner_path.as_ref().and_then(|path| path.to_str()) {
            println!("cargo:rerun-if-changed={scanner_path}");
        }
        if let Some(parser_path) = parser_path.to_str() {
            println!("cargo:rerun-if-changed={parser_path}");
        }
    }

    let recompile = needs_recompile(&library_path, &parser_path, scanner_path.as_ref())?;

    if !recompile {
        return Ok(BuildStatus::AlreadyBuilt);
    }

    let mut config = cc::Build::new();
    config.cpp(true).opt_level(3).cargo_metadata(false).host(BUILD_TARGET).target(BUILD_TARGET);
    let compiler = config.get_compiler();
    let mut command = Command::new(compiler.path());
    command.current_dir(src_path);
    for (key, value) in compiler.env() {
        command.env(key, value);
    }

    command.args(compiler.args());
    // used to delay dropping the temporary object file until after the compilation is complete
    let _path_guard;

    if compiler.is_like_msvc() {
        command.args(["/nologo", "/LD", "/I"]).arg(header_path).arg("/utf-8").arg("/std:c11");
        if let Some(scanner_path) = scanner_path.as_ref() {
            if scanner_path.extension() == Some("c".as_ref()) {
                command.arg(scanner_path);
            } else {
                let mut cpp_command = Command::new(compiler.path());
                cpp_command.current_dir(src_path);
                for (key, value) in compiler.env() {
                    cpp_command.env(key, value);
                }
                cpp_command.args(compiler.args());
                let object_file =
                    library_path.with_file_name(format!("{}_scanner.obj", &grammar.grammar_id));
                cpp_command
                    .args(["/nologo", "/LD", "/I"])
                    .arg(header_path)
                    .arg("/utf-8")
                    .arg("/std:c++14")
                    .arg(format!("/Fo{}", object_file.display()))
                    .arg("/c")
                    .arg(scanner_path);
                let output =
                    cpp_command.output().context(CompilerSpawnSnafu { compiler: "C++" })?;

                ensure!(
                    output.status.success(),
                    CompilerFailedSnafu {
                        stage: "scanner",
                        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
                    }
                );
                command.arg(&object_file);
                _path_guard = TempPath::try_from_path(&object_file)
                    .context(TempPathGuardSnafu { path: object_file })?;
            }
        }

        command
            .arg(parser_path)
            .arg("/link")
            .arg(format!("/out:{}", library_path.to_str().unwrap()));
    } else {
        #[cfg(not(windows))]
        command.arg("-fPIC");

        command
            .arg("-shared")
            .arg("-fno-exceptions")
            .arg("-I")
            .arg(header_path)
            .arg("-o")
            .arg(&library_path);

        if let Some(scanner_path) = scanner_path.as_ref() {
            if scanner_path.extension() == Some("c".as_ref()) {
                command.arg("-xc").arg("-std=c11").arg(scanner_path);
            } else {
                let mut cpp_command = Command::new(compiler.path());
                cpp_command.current_dir(src_path);
                for (key, value) in compiler.env() {
                    cpp_command.env(key, value);
                }
                cpp_command.args(compiler.args());
                let object_file =
                    library_path.with_file_name(format!("{}_scanner.o", &grammar.grammar_id));

                #[cfg(not(windows))]
                cpp_command.arg("-fPIC");

                cpp_command
                    .arg("-fno-exceptions")
                    .arg("-I")
                    .arg(header_path)
                    .arg("-o")
                    .arg(&object_file)
                    .arg("-std=c++14")
                    .arg("-c")
                    .arg(scanner_path);
                let output =
                    cpp_command.output().context(CompilerSpawnSnafu { compiler: "C++" })?;
                ensure!(
                    output.status.success(),
                    CompilerFailedSnafu {
                        stage: "scanner",
                        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
                    }
                );

                command.arg(&object_file);
                _path_guard = TempPath::try_from_path(&object_file)
                    .context(TempPathGuardSnafu { path: object_file })?;
            }
        }
        command.arg("-xc").arg("-std=c11").arg(parser_path);
        if cfg!(all(unix, not(any(target_os = "macos", target_os = "illumos")))) {
            command.arg("-Wl,-z,relro,-z,now");
        }
    }

    let output = command.output().context(CompilerSpawnSnafu { compiler: "C/C++" })?;
    ensure!(
        output.status.success(),
        CompilerFailedSnafu {
            stage: "parser",
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    );

    Ok(BuildStatus::Built)
}

fn needs_recompile(
    lib_path: &Path,
    parser_c_path: &Path,
    scanner_path: Option<&PathBuf>,
) -> Result<bool> {
    if !lib_path.exists() {
        return Ok(true);
    }
    let lib_mtime = mtime(lib_path)?;
    if mtime(parser_c_path)? > lib_mtime {
        return Ok(true);
    }
    if let Some(scanner_path) = scanner_path
        && mtime(scanner_path)? > lib_mtime
    {
        return Ok(true);
    }
    Ok(false)
}

fn mtime(path: &Path) -> Result<SystemTime> {
    let metadata = fs::metadata(path).context(MetadataSnafu { path: path.to_path_buf() })?;
    metadata.modified().context(ModifiedTimeSnafu { path: path.to_path_buf() })
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use tempfile::TempDir;

    use super::*;

    fn run(cmd: &mut Command) {
        let status = cmd.status().expect("spawn git");
        assert!(status.success(), "git failed: {cmd:?}");
    }

    fn init_repo_with_empty_commit(dir: &Path, remote: &str) {
        run(Command::new("git").current_dir(dir).args(["init", "-q"]));
        run(Command::new("git").current_dir(dir).args([
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "--allow-empty",
            "-q",
            "-m",
            "init",
        ]));
        run(Command::new("git").current_dir(dir).args(["remote", "add", REMOTE_NAME, remote]));
    }

    #[test]
    fn canonical_remote_treats_https_and_ssh_github_as_equal() {
        assert_eq!(
            canonical_remote("https://github.com/X/Y.git"),
            canonical_remote("ssh://git@github.com/X/Y.git"),
        );
        assert_eq!(
            canonical_remote("https://github.com/X/Y"),
            canonical_remote("ssh://git@github.com/X/Y"),
        );
    }

    #[test]
    fn inspect_source_reports_missing_when_dir_absent() {
        let grammar = GrammarConfiguration {
            grammar_id: "x".into(),
            source: GrammarSource::Git {
                remote: "git@example.com:x.git".into(),
                revision: "abc".into(),
                subpath: None,
            },
        };
        assert_eq!(inspect_source(&grammar).unwrap(), SourceStatus::Missing);
    }

    #[test]
    fn inspect_source_reports_fetched_when_revision_matches() {
        let remote = "git@example.com:x.git";
        let dir = TempDir::new().unwrap();
        init_repo_with_empty_commit(dir.path(), remote);

        // Use the SHA the empty commit actually produced so the configured
        // revision resolves to what `rev-parse HEAD` returns.
        let rev = String::from_utf8(
            Command::new("git")
                .current_dir(dir.path())
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_string();
        let grammar = GrammarConfiguration {
            grammar_id: "x".into(),
            source: GrammarSource::Git {
                remote: remote.into(),
                revision: rev.clone(),
                subpath: None,
            },
        };

        let resolved = inspect_source_with_dir_override(&grammar, dir.path()).unwrap();
        match resolved {
            SourceStatus::Fetched { revision, remote: r } => {
                assert_eq!(revision, rev);
                assert_eq!(r, remote);
            }
            other => panic!("expected Fetched, got {other:?}"),
        }
        // dir is dropped here and removed.
    }

    #[test]
    fn inspect_source_reports_stale_when_revision_does_not_resolve() {
        let remote = "git@example.com:x.git";
        let dir = TempDir::new().unwrap();
        init_repo_with_empty_commit(dir.path(), remote);

        let grammar = GrammarConfiguration {
            grammar_id: "x".into(),
            source: GrammarSource::Git {
                remote: remote.into(),
                revision: "deadbeef0000000000000000000000000000aaaa".into(),
                subpath: None,
            },
        };
        let resolved = inspect_source_with_dir_override(&grammar, dir.path()).unwrap();
        assert!(matches!(resolved, SourceStatus::Stale { .. }), "got {resolved:?}");
    }

    #[test]
    fn inspect_source_propagates_rev_parse_failure() {
        let remote = "git@example.com:x.git";
        // Bare directory; not a git checkout, so `rev-parse HEAD` fails.
        let dir = TempDir::new().unwrap();
        let grammar = GrammarConfiguration {
            grammar_id: "x".into(),
            source: GrammarSource::Git {
                remote: remote.into(),
                revision: "main".into(),
                subpath: None,
            },
        };
        let err = inspect_source_with_dir_override(&grammar, dir.path())
            .expect_err("non-checkout dir should propagate the git failure");
        assert!(err.to_string().contains("rev-parse HEAD"), "got: {err}");
    }

    #[test]
    fn inspect_source_reports_local_missing() {
        // Path that does not exist; TempDir guarantees no parent pollution.
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("does_not_exist");
        let grammar = GrammarConfiguration {
            grammar_id: "x".into(),
            source: GrammarSource::Local { path: path.to_string_lossy().into() },
        };
        assert!(matches!(inspect_source(&grammar).unwrap(), SourceStatus::LocalMissing { .. }));
    }

    #[test]
    fn inspect_source_reports_local_present() {
        let dir = TempDir::new().unwrap();
        let grammar = GrammarConfiguration {
            grammar_id: "x".into(),
            source: GrammarSource::Local { path: dir.path().to_string_lossy().into() },
        };
        assert!(matches!(inspect_source(&grammar).unwrap(), SourceStatus::Local { .. }));
    }

    /// Mirror of `inspect_source` that lets the test point at an arbitrary
    /// checkout, so tests don't depend on the cache runtime dir.
    fn inspect_source_with_dir_override(
        grammar: &GrammarConfiguration,
        dir: &Path,
    ) -> std::result::Result<SourceStatus, GrammarToolsError> {
        match &grammar.source {
            GrammarSource::Local { path } => {
                let path = PathBuf::from(path);
                if path.exists() {
                    Ok(SourceStatus::Local { path })
                } else {
                    Ok(SourceStatus::LocalMissing { path })
                }
            }
            GrammarSource::Git { remote, revision, .. } => {
                if !dir.exists() {
                    return Ok(SourceStatus::Missing);
                }
                let rev = git(dir, ["rev-parse", "HEAD"])?;
                let remote_url = git(dir, ["remote", "get-url", REMOTE_NAME])?;
                let target = git(dir, ["rev-parse", "--verify", revision.as_str()])?;
                if rev != target {
                    Ok(SourceStatus::Stale {
                        detail: format!("on {rev}, expected {revision} ({target})"),
                    })
                } else if canonical_remote(&remote_url) != canonical_remote(remote) {
                    Ok(SourceStatus::Stale {
                        detail: format!("remote is {remote_url}, expected {remote}"),
                    })
                } else {
                    Ok(SourceStatus::Fetched { revision: target, remote: remote_url })
                }
            }
        }
    }
}
