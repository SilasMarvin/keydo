use std::collections::HashMap;
use std::env;
use std::ffi::OsStr;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::ExitCode;
use std::process::ExitStatus;

fn main() -> ExitCode {
    // cargo xtask <subcmd> [args...]
    let mut args = env::args_os().skip(1);
    let Some(first) = args.next() else {
        print_top_level_help();
        return ExitCode::from(2);
    };

    // Disallow invoking internal helper scripts directly
    if first.to_string_lossy().starts_with("xtask-") {
        eprintln!("xtask: '{first:?}' is internal and not invokable");
        return ExitCode::from(2);
    }

    // Handle help commands: `cargo xtask help [<crate>]` or `cargo xtask <crate> help`
    if is_help(first.as_os_str()) {
        let maybe_crate = args.next();
        if let Some(crate_key) = maybe_crate {
            print_crate_help(crate_key);
        } else {
            print_top_level_help();
        }
        return ExitCode::SUCCESS;
    }

    let scripts_dir = workspace_root().join("crates/xtask/bin");

    // First treat as a top-level workspace task (from crates/xtask/bin)
    if let Some(script_path) = resolve_script(&scripts_dir, first.as_os_str()) {
        let rest: Vec<OsString> = args.collect();
        if rest.len() == 1 && is_help(rest[0].as_os_str()) {
            print_workspace_task_help(first.as_os_str());
            return ExitCode::SUCCESS;
        }
        return exec_script(&script_path, &rest);
    }

    // Otherwise, treat as per-crate subcommand: cargo xtask <crate> <task> [args...]
    let crates = discover_crates();
    let crate_key = first;
    let Some(krate) = resolve_crate(&crates, crate_key.as_os_str()) else {
        eprintln!("xtask: unknown subcommand or crate: {:?}", crate_key);
        eprintln!("");
        print_top_level_help();
        return ExitCode::from(1);
    };

    // Support `cargo xtask <crate> help`
    let task = match args.next() {
        Some(next) if is_help(next.as_os_str()) => {
            print_crate_help(OsString::from(krate.alias.clone()));
            return ExitCode::SUCCESS;
        }
        Some(next) => next,
        None => {
            print_crate_help(OsString::from(krate.alias.clone()));
            return ExitCode::from(2);
        }
    };

    if task.to_string_lossy().starts_with("xtask-") {
        eprintln!("xtask: '{task:?}' is internal and not invokable");
        return ExitCode::from(2);
    }

    let crate_task_dir = krate.path.join(".xtask");
    let rest: Vec<OsString> = args.collect();

    // If user asked for help specifically for this task (single trailing arg), show it
    if rest.len() == 1 && is_help(rest[0].as_os_str()) {
        let task_str = task.to_string_lossy().into_owned();
        print_task_help(&krate, task_str);
        return ExitCode::SUCCESS;
    }

    let Some(script_path) = resolve_script(&crate_task_dir, task.as_os_str()) else {
        eprintln!("xtask: crate '{}' has no task named '{:?}'", krate.name, task);
        eprintln!("");
        print_crate_help(OsString::from(krate.alias.clone()));
        return ExitCode::from(1);
    };
    exec_script(&script_path, &rest)
}

#[inline]
fn resolve_script(dir: &Path, name: &OsStr) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.exists() {
        return Some(direct);
    }
    for ext in [".sh", ".bash"] {
        let mut with_ext: OsString = name.to_owned();
        with_ext.push(ext);
        let cand = dir.join(with_ext);
        if cand.exists() {
            return Some(cand);
        }
    }
    None
}

#[inline]
fn workspace_root() -> PathBuf {
    let this = Path::new(env!("CARGO_MANIFEST_DIR"));
    this.ancestors().nth(2).unwrap_or(this).to_path_buf()
}

#[inline]
fn exit_from(status: ExitStatus) -> ExitCode {
    if status.success() { ExitCode::SUCCESS } else { ExitCode::from(1) }
}

#[inline]
fn exec_script(script_path: &Path, rest: &[OsString]) -> ExitCode {
    // Always prefer a virtualenv Python by prepending its bin dir to PATH
    // so scripts with shebangs like `#!/usr/bin/env python3` pick the venv.
    match prepare_command(Command::new(script_path), script_path).args(rest).status() {
        Ok(status) => exit_from(status),
        Err(e_primary) => {
            // Fall back to bash/sh for scripts without shebangs
            match prepare_command(Command::new("bash"), script_path)
                .arg(script_path)
                .args(rest)
                .status()
            {
                Ok(status) => exit_from(status),
                Err(e_bash) if e_bash.kind() == io::ErrorKind::NotFound => {
                    match prepare_command(Command::new("sh"), script_path)
                        .arg(script_path)
                        .args(rest)
                        .status()
                    {
                        Ok(status) => exit_from(status),
                        Err(e_sh) => {
                            eprintln!(
                                "xtask: failed to execute {:?} via primary and fallbacks. primary err: {e_primary}; bash err: {e_bash}; sh err: {e_sh}",
                                script_path
                            );
                            ExitCode::from(1)
                        }
                    }
                }
                Err(e_bash) => {
                    eprintln!(
                        "xtask: failed to execute {:?} and bash fallback. primary err: {e_primary}; bash err: {e_bash}",
                        script_path
                    );
                    ExitCode::from(1)
                }
            }
        }
    }
}

fn prepare_command(mut cmd: Command, script_path: &Path) -> Command {
    if let Some((venv_root, venv_bin)) = resolve_venv_paths(script_path) {
        // Prepend venv bin to PATH
        let mut paths: Vec<PathBuf> = vec![venv_bin];
        if let Some(old) = env::var_os("PATH") {
            paths.extend(env::split_paths(&old));
        }
        if let Ok(joined) = env::join_paths(paths) {
            cmd.env("PATH", joined);
        }
        cmd.env("VIRTUAL_ENV", venv_root);
    }
    cmd
}

fn resolve_venv_paths(script_path: &Path) -> Option<(PathBuf, PathBuf)> {
    let bin_dir = if cfg!(windows) { "Scripts" } else { "bin" };

    // 1) XTASK_VENV (root)
    if let Ok(root) = env::var("XTASK_VENV") {
        let root = PathBuf::from(root);
        let bin = root.join(bin_dir);
        if bin.exists() {
            return Some((root, bin));
        }
    }

    // 2) VIRTUAL_ENV (root)
    if let Ok(root) = env::var("VIRTUAL_ENV") {
        let root = PathBuf::from(root);
        let bin = root.join(bin_dir);
        if bin.exists() {
            return Some((root, bin));
        }
    }

    // 3) .venv under crate root (script_path is .../.xtask/<task> or .../bin/<task>)
    if let Some(crate_root) = script_path.parent().and_then(|p| p.parent()) {
        let root = crate_root.join(".venv");
        let bin = root.join(bin_dir);
        if bin.exists() {
            return Some((root, bin));
        }
    }

    // 4) .venv under workspace root
    let root = workspace_root().join(".venv");
    let bin = root.join(bin_dir);
    if bin.exists() {
        return Some((root, bin));
    }

    None
}

#[derive(Clone, Debug)]
struct CrateEntry {
    name: String,
    alias: String,
    path: PathBuf,
}

fn discover_crates() -> Vec<CrateEntry> {
    let mut out = Vec::new();
    let crates_dir = workspace_root().join("crates");
    let Ok(read_dir) = fs::read_dir(&crates_dir) else { return out };

    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if !path.join("Cargo.toml").exists() {
            continue;
        }
        let name = match path.file_name().and_then(|n| n.to_str()) {
            Some(s) => s.to_string(),
            None => continue,
        };

        // Add optional aliasing here
        let alias = name.clone();

        out.push(CrateEntry { name, alias, path });
    }
    out
}

fn resolve_crate<'a>(crates: &'a [CrateEntry], key: &OsStr) -> Option<&'a CrateEntry> {
    let key = key.to_string_lossy();
    crates.iter().find(|c| c.alias == key).or_else(|| crates.iter().find(|c| c.name == key))
}

fn is_help(arg: &OsStr) -> bool {
    matches!(arg.to_str(), Some("help" | "-h" | "--help"))
}

fn list_task_names(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let Ok(read_dir) = fs::read_dir(dir) else { return names };
    for entry in read_dir.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let fname = match p.file_name().and_then(|n| n.to_str()) {
            Some(s) => s,
            None => continue,
        };
        if fname == "index.toml"
            || fname.starts_with('.')
            || fname == "xtask-utils"
            || fname.starts_with("xtask-")
        {
            continue;
        }
        let display = fname.trim_end_matches(".sh").trim_end_matches(".bash").to_string();
        names.push(display);
    }
    names.sort();
    names.dedup();
    names
}

fn print_top_level_help() {
    let root = workspace_root();
    let workspace_bin = root.join("crates/xtask/bin");
    let work_tasks = list_task_names(&workspace_bin);

    let crates = discover_crates();

    if let Some(idx) = read_help_index(&root) {
        if let Some(usage) = idx.usage.as_deref() {
            eprintln!("{}\n", usage);
        } else {
            eprintln!(
                "usage: cargo xtask <workspace-task> [args...]\n       cargo xtask <crate> <task> [args...]\n       cargo xtask help [<crate>]\n"
            );
        }
        if let Some(long) = idx.long.as_deref() {
            eprintln!("{}\n", long);
        } else if let Some(short) = idx.short.as_deref() {
            eprintln!("{}\n", short);
        }

        if !work_tasks.is_empty() {
            eprintln!("workspace tasks:");
            for t in work_tasks {
                if let Some(sc) = idx.subcommand.get(&t) {
                    if let Some(s) = sc.short.as_deref() {
                        eprintln!("  {} - {}", t, s);
                        continue;
                    }
                }
                eprintln!("  {t}");
            }
            eprintln!("");
        }
    } else {
        eprintln!(
            "usage: cargo xtask <workspace-task> [args...]\n       cargo xtask <crate> <task> [args...]\n       cargo xtask help [<crate>]\n"
        );
        if !work_tasks.is_empty() {
            eprintln!("workspace tasks:");
            for t in work_tasks {
                eprintln!("  {t}");
            }
            eprintln!("");
        }
    }

    if !crates.is_empty() {
        eprintln!("available crates (aliases):");
        for c in crates {
            let is_mox = c.name.starts_with("mox_") || c.name.starts_with("mox-");
            let has_xtask = c.path.join(".xtask").is_dir();
            if is_mox && has_xtask {
                eprintln!("  {}  (alias: {})", c.name, c.alias);
            } else {
                eprintln!("  {}", c.name);
            }
        }
        eprintln!("");
        eprintln!("examples:");
        eprintln!("  cargo xtask format");
        eprintln!("  cargo xtask build --release");
        eprintln!("  cargo xtask client bench-find");
    }
}

fn print_workspace_task_help(task: &OsStr) {
    let workspace_root = workspace_root();
    if let Some(idx) = read_help_index(&workspace_root) {
        let task_str = task.to_string_lossy();
        if let Some(sc) = idx.subcommand.get(task_str.as_ref()) {
            if let Some(usage) = sc.usage.as_deref() {
                eprintln!("{}\n", usage);
            } else {
                eprintln!("usage: cargo xtask {} [args...]\n", task_str);
            }
            if let Some(long) = sc.long.as_deref() {
                eprintln!("{}", long);
            } else if let Some(short) = sc.short.as_deref() {
                eprintln!("{}", short);
            }
            return;
        }
    }
    eprintln!("usage: cargo xtask {} [args...]\n", task.to_string_lossy());
    eprintln!("(no additional help available)");
}

fn print_crate_help(crate_key: OsString) {
    let crates = discover_crates();
    let Some(krate) = resolve_crate(&crates, crate_key.as_os_str()) else {
        eprintln!("xtask: unknown crate: {:?}", crate_key);
        eprintln!("");
        print_top_level_help();
        return;
    };

    let xtask_dir = krate.path.join(".xtask");
    let tasks = list_task_names(&xtask_dir);
    if let Some(idx) = read_help_index(&krate.path) {
        if let Some(usage) = idx.usage.as_deref() {
            eprintln!("{}\n", usage);
        } else {
            eprintln!("usage: cargo xtask {} <task> [args...]\n", krate.alias);
        }
        if let Some(long) = idx.long.as_deref() {
            eprintln!("{}\n", long);
        } else if let Some(short) = idx.short.as_deref() {
            eprintln!("{}\n", short);
        }

        if tasks.is_empty() {
            eprintln!("no crate-specific tasks found in {}/.xtask", krate.name);
            return;
        }
        eprintln!("{} tasks:", krate.alias);
        for t in tasks {
            if let Some(sc) = idx.subcommand.get(&t) {
                if let Some(s) = sc.short.as_deref() {
                    eprintln!("  {} - {}", t, s);
                    continue;
                }
            }
            eprintln!("  {}", t);
        }
        return;
    }

    eprintln!("usage: cargo xtask {} <task> [args...]\n", krate.alias);
    if tasks.is_empty() {
        eprintln!("no crate-specific tasks found in {}/.xtask", krate.name);
        return;
    }
    eprintln!("{} tasks:", krate.alias);
    for t in tasks {
        eprintln!("  {t}");
    }
}

#[derive(Debug, Default, serde::Deserialize)]
struct HelpIndex {
    usage: Option<String>,
    short: Option<String>,
    long: Option<String>,
    #[serde(default)]
    subcommand: HashMap<String, CommandHelp>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct CommandHelp {
    usage: Option<String>,
    short: Option<String>,
    long: Option<String>,
}

fn read_help_index(dir: &Path) -> Option<HelpIndex> {
    let path = dir.join("index.toml");
    let Ok(data) = fs::read_to_string(path) else { return None };
    toml::from_str::<HelpIndex>(&data).ok()
}

fn print_task_help(krate: &CrateEntry, task: String) {
    if let Some(idx) = read_help_index(&krate.path) {
        if let Some(sc) = idx.subcommand.get(&task) {
            if let Some(usage) = sc.usage.as_deref() {
                eprintln!("{}\n", usage);
            } else {
                eprintln!("usage: cargo xtask {} {} [args...]\n", krate.alias, task);
            }
            if let Some(long) = sc.long.as_deref() {
                eprintln!("{}", long);
            } else if let Some(short) = sc.short.as_deref() {
                eprintln!("{}", short);
            }
            return;
        }
    }
    // Fallback when no index or no entry
    eprintln!("usage: cargo xtask {} {} [args...]\n", krate.alias, task);
    eprintln!("(no additional help available)");
}
