use std::path::PathBuf;

use keydo_loader::grammar::tools::GrammarConfiguration;
use keydo_loader::grammar::tools::get_grammar_configs;
use keydo_loader::grammar::tools::inspect_source;
use snafu::Snafu;
use toml::Value;

#[derive(Debug, Snafu)]
pub enum HealthError {
    #[snafu(transparent)]
    Config { source: keydo_loader::config::ConfigError },

    #[snafu(transparent)]
    GrammarTools { source: keydo_loader::grammar::tools::GrammarToolsError },
}

enum GrammarStatus {
    /// No `[[grammar]]` is configured for this language.
    NotConfigured,
    /// The shared library could not be found in any runtime directory.
    Missing,
    /// The shared library was found and loaded successfully.
    Loaded,
    /// The shared library was found but failed to load.
    Error(String),
}

impl GrammarStatus {
    fn label(&self) -> &str {
        match self {
            GrammarStatus::NotConfigured => "NONE",
            GrammarStatus::Missing => "MISSING",
            GrammarStatus::Loaded => "LOADED",
            GrammarStatus::Error(_) => "ERROR",
        }
    }
}

pub fn check() -> Result<(), HealthError> {
    let config = keydo_loader::config::user_lang_config()?;

    let languages = config.get("language").and_then(Value::as_array).cloned().unwrap_or_default();

    let configured_grammars = get_grammar_configs()?;
    let grammars_by_name: std::collections::HashMap<&str, &GrammarConfiguration> =
        configured_grammars.iter().map(|g| (g.grammar_id.as_str(), g)).collect();

    println!("{:<20} {:<10} {:<10} {:<12}", "language", "source", "grammar", "highlights");
    println!("{:-<20} {:-<10} {:-<10} {:-<12}", "", "", "", "");

    let mut needs_help = false;
    let mut load_errors = Vec::new();
    let mut source_warnings = Vec::new();
    let mut inspect_errors = Vec::new();

    for entry in languages {
        let name = entry.get("name").and_then(Value::as_str).unwrap_or("<unknown>");
        // Fall back to the language name when the language declares its own
        // `grammar` key naming a different parser (mirrors `compile_syntax_config`).
        let parser_name = entry.get("grammar").and_then(Value::as_str).unwrap_or(name);

        let grammar =
            if grammars_by_name.contains_key(parser_name) || entry.get("grammar").is_some() {
                // The only honest test of "will this load at startup".
                match keydo_loader::grammar::runtime::get_language(parser_name) {
                    Ok(Some(_)) => GrammarStatus::Loaded,
                    Ok(None) => GrammarStatus::Missing,
                    Err(err) => GrammarStatus::Error(err.to_string()),
                }
            } else {
                GrammarStatus::NotConfigured
            };

        let source = grammars_by_name.get(parser_name).map(|g| inspect_source(g));
        let (source_label, source_actionable) = match &source {
            None => ("NONE", false),
            Some(Ok(status)) => (status.label(), status.is_actionable()),
            Some(Err(err)) => {
                inspect_errors.push((name.to_string(), err.to_string()));
                ("ERROR", true)
            }
        };

        let highlights_rel = PathBuf::from("queries").join(name).join("highlights.scm");
        let highlights = keydo_loader::find_existing_runtime_file(&highlights_rel).is_some();

        // A `Loaded` grammar with no highlights query is the silent-no-highlighting trap.
        if matches!(grammar, GrammarStatus::Loaded) && !highlights {
            needs_help = true;
        }
        if matches!(grammar, GrammarStatus::Missing | GrammarStatus::Error(_)) {
            needs_help = true;
        }
        if source_actionable {
            source_warnings.push((name.to_string(), source_label.to_string()));
        }
        if let GrammarStatus::Error(err) = &grammar {
            load_errors.push((name.to_string(), err.clone()));
        }

        println!(
            "{:<20} {:<10} {:<10} {:<12}",
            name,
            source_label,
            grammar.label(),
            if highlights { "yes" } else { "MISSING" },
        );
    }

    for (name, err) in &load_errors {
        println!("\n  grammar load error for '{name}': {err}");
    }

    if !source_warnings.is_empty() {
        println!("\nSource problems:");
        for (name, label) in &source_warnings {
            println!("  {name:<20} {label}");
        }
    }

    if !inspect_errors.is_empty() {
        println!("\nSource inspection errors:");
        for (name, err) in &inspect_errors {
            println!("  {name:<20} {err}");
        }
    }

    if needs_help || !source_warnings.is_empty() {
        println!("\nRuntime directories searched (highest priority first):");
        for (index, dir) in keydo_loader::runtime_dirs().iter().enumerate() {
            let exists = if dir.exists() { "exists" } else { "missing" };
            println!("  {:>2}. {} ({exists})", index + 1, dir.display());
        }
        println!(
            "\nA 'loaded' grammar with 'MISSING' highlights means the parser is present but no \
             queries/<lang>/highlights.scm was found in any directory above — the file will open \
             without syntax highlighting. Place the queries in one of those dirs or set \
             KEYDO_RUNTIME.\nA 'MISSING' or 'STALE' source means `kdc --grammar --fetch` has not \
             been run (or the configured revision changed); `kdc --grammar --build` cannot \
             succeed until the source is fetched."
        );
    }

    Ok(())
}
