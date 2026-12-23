use std::ffi::OsString;
use std::fs;
use std::io;
use std::io::BufRead;
use std::io::IsTerminal;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;

use crate::editor;
use crate::editor::EditorError;
use crate::install;
use crate::install::InstallError;
use crate::utils::expand_home;

const STARTER_CARGO_TOML: &str = include_str!("../starter/Cargo.toml.in");

/// The files `kdc --setup` writes, relative to the editor's directory.
const STARTER_FILES: [(&str, &str); 5] = [
    ("Cargo.toml", STARTER_CARGO_TOML),
    ("README.md", include_str!("../starter/README.md")),
    ("AGENTS.md", include_str!("../starter/AGENTS.md")),
    ("src/main.rs", include_str!("../starter/src/main.rs")),
    ("src/status_line.rs", include_str!("../starter/src/status_line.rs")),
];

#[derive(Debug, Snafu)]
pub enum SetupError {
    #[snafu(display("kdc --setup is interactive; pass --yes to accept every step"))]
    NotInteractive,

    #[snafu(display("Cannot find a home directory; pass --config <PATH>"))]
    NoHomeDir,

    #[snafu(display("Cannot resolve {}", path.display()))]
    ResolvePath { path: PathBuf, source: io::Error },

    #[snafu(display("Cannot use {} as the editor directory", path.display()))]
    Inspect { path: PathBuf, source: io::Error },

    #[snafu(display("Failed to write {}", path.display()))]
    Write { path: PathBuf, source: io::Error },

    #[snafu(display("Failed to read an answer"))]
    Prompt { source: io::Error },

    #[snafu(transparent)]
    Install { source: InstallError },

    #[snafu(transparent)]
    Grammar { source: EditorError },
}

/// Runs `kdc --setup` against the terminal.
pub fn setup(config: Option<&Path>, yes: bool) -> Result<(), SetupError> {
    ensure!(yes || io::stdin().is_terminal(), NotInteractiveSnafu);
    let home = std::env::var_os("HOME");
    let path = match config {
        Some(path) => expand_home(path, home.as_deref()).ok_or(SetupError::NoHomeDir)?,
        None => {
            default_dir(std::env::var_os("XDG_CONFIG_HOME"), home).ok_or(SetupError::NoHomeDir)?
        }
    };
    let path = std::path::absolute(&path).context(ResolvePathSnafu { path: &path })?;
    let mut prompt = Prompt { input: io::stdin().lock(), output: io::stdout(), yes };
    run(&path, &mut prompt, &Steps { install: install::install, grammars: build_grammars })
}

fn build_grammars() -> Result<(), EditorError> {
    editor::fetch_grammars(&[])?;
    editor::build_grammars(&[])
}

/// `$XDG_CONFIG_HOME/keydo`, else `~/.config/keydo`, on every platform.
fn default_dir(xdg_config_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let config_home = xdg_config_home
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|home| PathBuf::from(home).join(".config")))?;
    Some(config_home.join("keydo"))
}

struct Steps {
    install: fn(&Path) -> Result<(), InstallError>,
    grammars: fn() -> Result<(), EditorError>,
}

fn run<R: BufRead, W: Write>(
    path: &Path,
    prompt: &mut Prompt<R, W>,
    steps: &Steps,
) -> Result<(), SetupError> {
    check_target(path)?;
    let shown = shell_word(path);

    let missing: Vec<_> = STARTER_FILES
        .iter()
        .filter(|(file, _)| fs::symlink_metadata(path.join(file)).is_err())
        .collect();
    if missing.is_empty() {
        prompt.say(&format!("Found your editor at {shown}"))?;
    } else {
        if !prompt.confirm(&format!("Create your editor at {shown}?"))? {
            prompt.say("Nothing written.")?;
            return Ok(());
        }
        write_files(path, &missing)?;
        prompt.say(&format!("Created {shown}"))?;
        for entry @ (file, _) in &STARTER_FILES {
            let kept = if missing.contains(&entry) { "" } else { " (kept existing)" };
            prompt.say(&format!("  {file}{kept}"))?;
        }
    }
    prompt.say("")?;

    let mut failure = None;
    let install = format!("kdc --install --config {shown}");
    let mut installed = prompt.confirm(&format!("Build and install it now? Runs `{install}`."))?;
    if installed && let Err(err) = (steps.install)(path) {
        prompt.say(&format!("Install failed: {err}"))?;
        installed = false;
        failure = Some(SetupError::from(err));
    }

    let grammars = "`kdc --grammar --fetch` and `kdc --grammar --build`";
    let mut built = false;
    // The editor builds its own grammars, and one from before a failed install may want others.
    if failure.is_none() {
        prompt.say("")?;
        built = prompt.confirm(&format!(
            "Fetch and build every tree-sitter grammar? Takes about 2 GB. Runs {grammars}."
        ))?;
        if built && let Err(err) = (steps.grammars)() {
            prompt.say(&format!("Grammars failed: {err}"))?;
            built = false;
            failure = Some(SetupError::from(err));
        }
    }

    prompt.say("")?;
    if !installed {
        prompt.say(&format!("Install your editor with `{install}`."))?;
    }
    if !built {
        prompt.say(&format!("Fetch and build grammars with {grammars}."))?;
        prompt
            .say("Name languages after either to take only those, as in `--fetch rust python`.")?;
    }
    prompt.say(&format!(
        "Run `kdc` to open your editor. To change it, edit {} and run `{install}`.",
        shell_word(&path.join("src/main.rs"))
    ))?;
    failure.map_or(Ok(()), Err)
}

fn check_target(path: &Path) -> Result<(), SetupError> {
    match fs::read_dir(path) {
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(SetupError::Inspect { path: path.to_path_buf(), source }),
    }
}

/// Writes each file, never replacing one that appeared since it was found missing.
fn write_files(root: &Path, files: &[&(&str, &str)]) -> Result<(), SetupError> {
    for (file, contents) in files {
        let path = root.join(file);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).context(WriteSnafu { path: parent })?;
        }
        fs::File::create_new(&path)
            .and_then(|mut created| created.write_all(contents.as_bytes()))
            .context(WriteSnafu { path: &path })?;
    }
    Ok(())
}

/// Quotes `path` for pasting into a shell when it holds anything but plain path characters.
fn shell_word(path: &Path) -> String {
    let path = path.to_string_lossy();
    let plain = |ch: char| ch.is_ascii_alphanumeric() || "/._-+@%:,=".contains(ch);
    if !path.is_empty() && path.chars().all(plain) {
        return path.into_owned();
    }
    format!("'{}'", path.replace('\'', r"'\''"))
}

struct Prompt<R, W> {
    input: R,
    output: W,
    yes: bool,
}

impl<R: BufRead, W: Write> Prompt<R, W> {
    /// Asks a yes/no question defaulting to yes; end of input answers no.
    fn confirm(&mut self, question: &str) -> Result<bool, SetupError> {
        loop {
            write!(self.output, "{question} [Y/n] ").context(PromptSnafu)?;
            if self.yes {
                writeln!(self.output, "y").context(PromptSnafu)?;
                return Ok(true);
            }
            self.output.flush().context(PromptSnafu)?;

            let mut answer = String::new();
            if self.input.read_line(&mut answer).context(PromptSnafu)? == 0 {
                writeln!(self.output).context(PromptSnafu)?;
                return Ok(false);
            }
            match answer.trim().to_ascii_lowercase().as_str() {
                "" | "y" | "yes" => return Ok(true),
                "n" | "no" => return Ok(false),
                _ => {}
            }
        }
    }

    fn say(&mut self, line: &str) -> Result<(), SetupError> {
        writeln!(self.output, "{line}").context(PromptSnafu)
    }
}

#[cfg(test)]
mod tests;
