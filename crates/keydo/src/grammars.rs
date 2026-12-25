//! Fetches and builds the Tree-sitter grammars an editor's languages use.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::channel;
use std::time::SystemTime;

use keydo_core::catalog::CatalogError;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::syntax::config::Grammar;
use keydo_core::syntax::config::GrammarSource;
use keydo_core::syntax::config::LanguageConfig;
use keydo_core::syntax::grammar::grammar_library_path;
use keydo_loader::config::cache_runtime_dir;
use keydo_stdx::error::with_causes;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;
use snafu::location;
use tempfile::TempPath;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum GrammarToolsError {
    #[snafu(transparent)]
    UnknownLanguage { source: CatalogError },

    #[snafu(display("Git is not available"))]
    GitUnavailable {
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not create the grammar directory {path:?}"))]
    CreateGrammarDir {
        path: PathBuf,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not run {command}"))]
    GitCommandSpawn {
        command: String,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not run {command}: {}", cause(stderr)))]
    GitCommandFailed {
        command: String,
        stdout: String,
        stderr: String,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not read the grammar directory {path:?}"))]
    ReadGrammarDir {
        path: PathBuf,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("The grammar directory {path:?} is empty"))]
    EmptyGrammarDir {
        path: PathBuf,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not run the {compiler} compiler"))]
    CompilerSpawn {
        compiler: &'static str,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not compile the parser during {stage}: {}", cause(stderr)))]
    CompilerFailed {
        stage: &'static str,
        stdout: String,
        stderr: String,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not read the metadata of {path:?}"))]
    Metadata {
        path: PathBuf,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not read the modified time of {path:?}"))]
    ModifiedTime {
        path: PathBuf,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not {action} {count} grammars"))]
    BatchFailures {
        action: &'static str,
        count: usize,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not create a temporary path guard for {path:?}"))]
    TempPathGuard {
        path: PathBuf,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not inspect the grammar source at {path:?}"))]
    InspectSource {
        path: PathBuf,
        #[snafu(source(from(GrammarToolsError, Box::new)))]
        source: Box<GrammarToolsError>,
        #[snafu(implicit)]
        location: Location,
    },
}

impl GrammarToolsError {
    /// What to do about the error, printed after it and its causes.
    pub(crate) fn advice(&self) -> Option<&'static str> {
        match self {
            Self::ReadGrammarDir { .. } | Self::EmptyGrammarDir { .. } => {
                Some("Fetch the grammar with `kdc --grammar --fetch LANGUAGE`.")
            }
            _ => None,
        }
    }
}

/// What to print for the grammars that could not be fetched or built: a line for each, then each
/// piece of advice they share, once.
fn failures<G: std::fmt::Display>(action: &str, errors: &[(G, GrammarToolsError)]) -> String {
    let len = errors.len();
    let mut printed = String::new();
    let mut advice = Vec::new();
    for (i, (grammar, error)) in errors.iter().enumerate() {
        let causes = with_causes(error);
        printed.push_str(&format!("Could not {action} {grammar} ({}/{len}): {causes}\n", i + 1));
        advice.extend(error.advice().filter(|it| !advice.contains(it)));
    }
    for advice in advice {
        printed.push_str(advice);
        printed.push('\n');
    }
    printed
}

/// The line of a command's error output that says what went wrong.
fn cause(stderr: &str) -> &str {
    let mut lines = stderr.lines().map(str::trim).filter(|line| !line.is_empty());
    let named = |line: &&str| line.contains("error") || line.contains("fatal");
    lines.clone().find(named).or(lines.next_back()).unwrap_or("no error output")
}

type Result<T> = std::result::Result<T, GrammarToolsError>;

const BUILD_TARGET: &str = env!("BUILD_TARGET");
const REMOTE_NAME: &str = "origin";

fn ensure_git_is_available() -> Result<()> {
    keydo_stdx::env::which("git").context(GitUnavailableSnafu)?;
    Ok(())
}

pub(crate) fn fetch(grammars: Vec<Grammar>) -> Result<()> {
    let remote = grammars.iter().filter(|g| matches!(g.source, GrammarSource::Git { .. })).count();
    if remote > 0 {
        ensure_git_is_available()?;
    }

    println!("Fetching {remote} grammars");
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
        println!("Skipped {} local grammars", non_git.len());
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
        print!("{}", failures("fetch", &errors));
        return Err(GrammarToolsError::BatchFailures {
            action: "fetch",
            count: errors.len(),
            location: location!(),
        });
    }

    Ok(())
}

pub(crate) fn build(grammars: Vec<Grammar>) -> Result<()> {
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
        print!("{}", failures("build", &errors));
        return Err(GrammarToolsError::BatchFailures {
            action: "build",
            count: errors.len(),
            location: location!(),
        });
    }

    Ok(())
}

/// The grammars of the languages `names` and of those embedded in them, or of every language when
/// `names` is empty. Each is there once, however many languages share it.
pub(crate) fn of(runtime: &GlobalRuntime, names: &[String]) -> Result<Vec<Grammar>> {
    let Some(catalog) = runtime.catalog::<LanguageConfig>() else { return Ok(Vec::new()) };
    let mut languages = Vec::new();
    if names.is_empty() {
        languages.extend(catalog.iter());
    } else {
        for name in names {
            languages.push(catalog.get(name)?);
        }
        let mut reached: HashSet<_> = languages.iter().map(|language| language.name()).collect();
        let mut next = 0;
        while let Some(language) = languages.get(next) {
            next += 1;
            let embedded = language.queries.embedded_languages();
            let embedded = embedded.filter_map(|name| catalog.get(name).ok());
            languages.extend(embedded.filter(|language| reached.insert(language.name())));
        }
    }
    let mut seen = HashSet::new();
    Ok(languages
        .into_iter()
        .filter_map(|language| language.grammar.as_ref())
        .filter(|grammar| seen.insert(&grammar.name))
        .cloned()
        .collect())
}

fn run_parallel<F, Res>(grammars: Vec<Grammar>, job: F) -> Vec<(String, Result<Res>)>
where
    F: Fn(Grammar) -> Result<Res> + Send + 'static + Clone,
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
            let _ = tx.send((grammar.name.clone(), job(grammar)));
        });
    }

    drop(tx);

    rx.iter().collect()
}

/// Resolved status of a configured grammar's source on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SourceStatus {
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
    pub(crate) fn label(&self) -> &'static str {
        match self {
            SourceStatus::Missing => "MISSING",
            SourceStatus::Fetched { .. } => "FETCHED",
            SourceStatus::Stale { .. } => "STALE",
            SourceStatus::LocalMissing { .. } => "MISSING",
            SourceStatus::Local { .. } => "LOCAL",
        }
    }

    /// What to do about it, if anything. `language` uses it. A grammar never
    /// fetched is one nobody asked for.
    pub(crate) fn problem(&self, language: &str) -> Option<String> {
        match self {
            SourceStatus::Stale { detail } => Some(format!(
                "its grammar source is {detail}; run `kdc --grammar --fetch {language}`, then the \
                 same with `--build`"
            )),
            SourceStatus::LocalMissing { path } => {
                Some(format!("its grammar source {} does not exist", path.display()))
            }
            SourceStatus::Missing | SourceStatus::Fetched { .. } | SourceStatus::Local { .. } => {
                None
            }
        }
    }
}

/// Resolves to where the source for `grammar` lives on disk.
fn grammar_source_dir(grammar: &Grammar) -> PathBuf {
    match &grammar.source {
        GrammarSource::Local { path } => PathBuf::from(path),
        GrammarSource::Git { .. } => {
            cache_runtime_dir().join("grammars").join("sources").join(&grammar.name)
        }
    }
}

/// Inspects the on-disk source for `grammar` without mutating it.
pub(crate) fn inspect_source(grammar: &Grammar) -> Result<SourceStatus> {
    inspect_source_at(grammar, None)
}

/// Like [`inspect_source`] but inspects the git checkout at `dir` instead of
/// the one resolved from the cache runtime layout.
fn inspect_source_at(grammar: &Grammar, dir: Option<&Path>) -> Result<SourceStatus> {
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
            let dir = dir.map_or_else(|| grammar_source_dir(grammar), Path::to_path_buf);
            if !dir.exists() {
                return Ok(SourceStatus::Missing);
            }
            let current_rev = git(&dir, ["rev-parse", "HEAD"])
                .context(InspectSourceSnafu { path: dir.clone() })?;
            let current_remote = git(&dir, ["remote", "get-url", REMOTE_NAME])
                .context(InspectSourceSnafu { path: dir.clone() })?;
            // Resolve the configured `revision` to the same SHA `HEAD` would
            // resolve to. Without this, a configured branch name (or anything
            // else non-SHA) would compare unequal to the SHA that
            // `fetch_grammar` checks out. A full SHA that `HEAD` is on needs
            // no resolving.
            let target_rev = if *revision == current_rev {
                current_rev.clone()
            } else {
                git(&dir, ["rev-parse", "--verify", revision.as_str()])
                    .context(InspectSourceSnafu { path: dir.clone() })?
            };

            if current_rev != target_rev {
                Ok(SourceStatus::Stale {
                    detail: format!("on {current_rev}, expected {revision} ({target_rev})"),
                })
            } else if canonical_remote(&current_remote) != canonical_remote(remote) {
                Ok(SourceStatus::Stale {
                    detail: format!("remote is {current_remote}, expected {remote}"),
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

fn fetch_grammar(grammar: Grammar) -> Result<FetchStatus> {
    let grammar_dir = grammar_source_dir(&grammar);
    if let GrammarSource::Git { remote, revision, .. } = &grammar.source {
        fs::create_dir_all(&grammar_dir)
            .context(CreateGrammarDirSnafu { path: grammar_dir.clone() })?;

        fetch_revision(&grammar_dir, remote, revision)
    } else {
        Ok(FetchStatus::NonGit)
    }
}

fn fetch_revision(grammar_dir: &Path, remote: &String, revision: &String) -> Result<FetchStatus> {
    // A `.git` can be there without being a repository, as when a cache cleaner emptied it.
    let is_new = git(grammar_dir, ["rev-parse", "--git-dir"]).is_err();
    if is_new {
        git(grammar_dir, ["init"])?;
    }

    if get_remote_url(grammar_dir).as_ref() != Some(remote) {
        set_remote(grammar_dir, remote)?;
    }

    if get_revision(grammar_dir).as_ref() != Some(revision) {
        git(grammar_dir, ["fetch", "--depth", "1", REMOTE_NAME, revision.as_str()])?;
        // Files left from an earlier repository would stop the checkout.
        let force = is_new.then_some("--force");
        git(grammar_dir, ["checkout"].into_iter().chain(force).chain([revision.as_str()]))?;

        Ok(FetchStatus::GitUpdated { revision: revision.to_string() })
    } else {
        Ok(FetchStatus::GitUpToDate)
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
    // Without a repository of its own, git would change the one `repository_dir` is inside.
    let above = repository_dir.parent().unwrap_or(repository_dir);
    let output = Command::new("git")
        .args(&args)
        .current_dir(repository_dir)
        .env("GIT_CEILING_DIRECTORIES", above)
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

fn build_grammar(grammar: Grammar) -> Result<BuildStatus> {
    let grammar_dir = grammar_source_dir(&grammar);

    let grammar_dir_entries =
        grammar_dir.read_dir().context(ReadGrammarDirSnafu { path: grammar_dir.clone() })?;

    ensure!(grammar_dir_entries.count() != 0, EmptyGrammarDirSnafu { path: grammar_dir.clone() });

    let path = match &grammar.source {
        GrammarSource::Git { subpath: Some(subpath), .. } => grammar_dir.join(subpath),
        _ => grammar_dir,
    }
    .join("src");

    let src = std::path::absolute(&path).context(ReadGrammarDirSnafu { path })?;
    build_tree_sitter_library(&src, grammar)
}

fn build_tree_sitter_library(src_path: &Path, grammar: Grammar) -> Result<BuildStatus> {
    let header_path = src_path;
    let parser_path = src_path.join("parser.c");
    let mut scanner_path = src_path.join("scanner.c");

    let scanner_path = if scanner_path.exists() {
        Some(scanner_path)
    } else {
        scanner_path.set_extension("cc");
        if scanner_path.exists() { Some(scanner_path) } else { None }
    };
    let parent = cache_runtime_dir().join("grammars");
    fs::create_dir_all(&parent).context(CreateGrammarDirSnafu { path: parent })?;
    let library_path = grammar_library_path(&grammar.name);

    let recompile = needs_recompile(&library_path, &parser_path, scanner_path.as_ref())?;

    if !recompile {
        return Ok(BuildStatus::AlreadyBuilt);
    }

    let mut config = cc::Build::new();
    config.cpp(true).opt_level(3).cargo_metadata(false).host(BUILD_TARGET).target(BUILD_TARGET);
    let compiler = config.get_compiler();
    let mut command = compiler.to_command();
    command.current_dir(src_path);
    // used to delay dropping the temporary object file until after the compilation is complete
    let _path_guard;

    if compiler.is_like_msvc() {
        command.args(["/nologo", "/LD", "/I"]).arg(header_path).arg("/utf-8").arg("/std:c11");
        if let Some(scanner_path) = scanner_path.as_ref() {
            if scanner_path.extension() == Some("c".as_ref()) {
                command.arg(scanner_path);
            } else {
                let mut cpp_command = compiler.to_command();
                cpp_command.current_dir(src_path);
                let object_file =
                    library_path.with_file_name(format!("{}_scanner.obj", grammar.name));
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
                let mut cpp_command = compiler.to_command();
                cpp_command.current_dir(src_path);
                let object_file =
                    library_path.with_file_name(format!("{}_scanner.o", grammar.name));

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

    #[test]
    fn grammars_that_failed_share_their_advice_once() {
        let empty = |path: &str| GrammarToolsError::EmptyGrammarDir {
            path: PathBuf::from(path),
            location: location!(),
        };
        let errors = [("rust", empty("/g/rust")), ("toml", empty("/g/toml"))];

        assert_eq!(
            failures("build", &errors),
            "Could not build rust (1/2): The grammar directory \"/g/rust\" is empty\n\
             Could not build toml (2/2): The grammar directory \"/g/toml\" is empty\n\
             Fetch the grammar with `kdc --grammar --fetch LANGUAGE`.\n"
        );
    }

    #[test]
    fn a_failed_command_says_why_on_one_line() {
        let git =
            "From https://example.com/a\nfatal: write error: No space left on device\nhint: b\n";
        assert_eq!(cause(git), "fatal: write error: No space left on device");
        assert_eq!(cause("one\ntwo\n\n"), "two");
        assert_eq!(cause(""), "no error output");
    }

    fn run(cmd: &mut Command) {
        let status = cmd.status().expect("spawn git");
        assert!(status.success(), "git failed: {cmd:?}");
    }

    #[test]
    fn a_damaged_repository_is_made_anew_without_touching_the_one_around_it() {
        let dir = TempDir::new().expect("temp dir");
        let upstream = dir.path().join("upstream");
        let around = dir.path().join("around");
        let grammar = around.join("target/grammar");
        fs::create_dir_all(&upstream).expect("a directory");
        fs::create_dir_all(grammar.join(".git/refs")).expect("a directory");
        init_repo_with_empty_commit(&upstream, "upstream");
        init_repo_with_empty_commit(&around, "around");
        let head = |repo: &Path| git(repo, ["rev-parse", "HEAD"]).expect("a commit");
        fs::write(upstream.join("parser.c"), "new").expect("a file");
        fs::write(grammar.join("parser.c"), "left over").expect("a file");
        run(Command::new("git").current_dir(&upstream).args(["add", "parser.c"]));
        run(Command::new("git").current_dir(&upstream).args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "-m",
            "parser",
        ]));
        let (pinned, before) = (head(&upstream), head(&around));

        let remote = upstream.to_str().expect("a UTF-8 path").to_owned();
        fetch_revision(&grammar, &remote, &pinned).expect("fetched");

        assert_eq!(head(&grammar), pinned);
        assert_eq!(fs::read_to_string(grammar.join("parser.c")).expect("a file"), "new");
        assert_eq!(head(&around), before);
        assert_eq!(get_remote_url(&around).as_deref(), Some("around"));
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
        let grammar = Grammar::git("x", "git@example.com:x.git", "abc");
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
        let grammar = Grammar::git("x", remote, rev.clone());

        let resolved = inspect_source_at(&grammar, Some(dir.path())).unwrap();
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

        let grammar = Grammar::git("x", remote, "deadbeef0000000000000000000000000000aaaa");
        let resolved = inspect_source_at(&grammar, Some(dir.path())).unwrap();
        assert!(matches!(resolved, SourceStatus::Stale { .. }), "got {resolved:?}");
    }

    #[test]
    fn inspect_source_propagates_rev_parse_failure() {
        let remote = "git@example.com:x.git";
        // Bare directory; not a git checkout, so `rev-parse HEAD` fails.
        let dir = TempDir::new().unwrap();
        let grammar = Grammar::git("x", remote, "main");
        let err = inspect_source_at(&grammar, Some(dir.path()))
            .expect_err("non-checkout dir should propagate the git failure");
        let shown = keydo_stdx::error::with_causes(&err);
        assert!(shown.contains("rev-parse HEAD"), "the cause names the command: {shown}");
    }

    #[test]
    fn inspect_source_reports_local_missing() {
        // Path that does not exist; TempDir guarantees no parent pollution.
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("does_not_exist");
        let grammar = Grammar::local("x", path.to_string_lossy());
        assert!(matches!(inspect_source(&grammar).unwrap(), SourceStatus::LocalMissing { .. }));
    }

    #[test]
    fn inspect_source_reports_local_present() {
        let dir = TempDir::new().unwrap();
        let grammar = Grammar::local("x", dir.path().to_string_lossy());
        assert!(matches!(inspect_source(&grammar).unwrap(), SourceStatus::Local { .. }));
    }

    #[test]
    fn the_grammars_of_a_language_include_the_ones_embedded_in_it() {
        let runtime = GlobalRuntime::built_in().unwrap();
        let names = |languages: &[&str]| -> Vec<_> {
            let languages: Vec<_> = languages.iter().map(ToString::to_string).collect();
            of(&runtime, &languages).unwrap().into_iter().map(|it| it.name).collect()
        };
        let markdown = names(&["markdown"]);
        for grammar in ["markdown", "markdown_inline", "html", "css"] {
            assert_eq!(markdown.iter().filter(|name| *name == grammar).count(), 1, "{markdown:?}");
        }
        assert!(!markdown.contains(&"lean".to_owned()), "{markdown:?}");
        assert!(names(&[]).len() > 300);

        let unknown = of(&runtime, &["pyhton".into()]).unwrap_err();
        assert!(unknown.to_string().contains("did you mean 'python'"), "{unknown}");
    }
}
