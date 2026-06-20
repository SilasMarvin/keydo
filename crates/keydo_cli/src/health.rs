use std::path::PathBuf;

use snafu::Snafu;
use toml::Value;

#[derive(Debug, Snafu)]
pub enum HealthError {
    #[snafu(transparent)]
    Config { source: keydo_loader::config::ConfigError },
}

// TODO: Put a toml deserializable struct here that has grammar and langauge configuration if we
// don't put one elsewhere.

/// Status of a language's parser, resolved through the *same* runtime-file
/// search the editor uses at load time (not a single hard-coded directory).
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
    // TODO: Use some helper that actually deserializes the configuration
    //
    // Or put the struct as mentioned in the comment above and deserialize into this
    let config = keydo_loader::config::user_lang_config()?;

    let languages = config.get("language").and_then(Value::as_array).cloned().unwrap_or_default();
    let grammars = config.get("grammar").and_then(Value::as_array).cloned().unwrap_or_default();

    let grammar_names = grammars
        .iter()
        .filter_map(|value| value.get("name").and_then(Value::as_str))
        .collect::<std::collections::HashSet<_>>();

    println!("{:<20} {:<10} {:<12}", "language", "grammar", "highlights");
    println!("{:-<20} {:-<10} {:-<12}", "", "", "");

    let mut any_problem = false;
    let mut load_errors = Vec::new();

    for entry in languages {
        let name = entry.get("name").and_then(Value::as_str).unwrap_or("<unknown>");
        // A language may point at a differently-named parser via its own `grammar` key;
        // fall back to the language name, mirroring `compile_syntax_config`.
        let parser_name = entry.get("grammar").and_then(Value::as_str).unwrap_or(name);

        let grammar = if grammar_names.contains(parser_name) || entry.get("grammar").is_some() {
            // Actually load it — the only honest test of "will this work".
            match keydo_loader::grammar::runtime::get_language(parser_name) {
                Ok(Some(_)) => GrammarStatus::Loaded,
                Ok(None) => GrammarStatus::Missing,
                Err(err) => GrammarStatus::Error(err.to_string()),
            }
        } else {
            GrammarStatus::NotConfigured
        };

        // Highlights are keyed by language name and resolved across all runtime dirs.
        let highlights_rel = PathBuf::from("queries").join(name).join("highlights.scm");
        let highlights = keydo_loader::find_existing_runtime_file(&highlights_rel).is_some();

        // A grammar with no highlights query is the silent-no-highlighting trap.
        if matches!(grammar, GrammarStatus::Loaded) && !highlights {
            any_problem = true;
        }
        if matches!(grammar, GrammarStatus::Missing | GrammarStatus::Error(_)) {
            any_problem = true;
        }
        if let GrammarStatus::Error(err) = &grammar {
            load_errors.push((name.to_string(), err.clone()));
        }

        println!(
            "{:<20} {:<10} {:<12}",
            name,
            grammar.label(),
            if highlights { "yes" } else { "MISSING" },
        );
    }

    for (name, err) in &load_errors {
        println!("\n  grammar load error for '{name}': {err}");
    }

    if any_problem {
        println!("\nRuntime directories searched (highest priority first):");
        for (index, dir) in keydo_loader::runtime_dirs().iter().enumerate() {
            let exists = if dir.exists() { "exists" } else { "missing" };
            println!("  {:>2}. {} ({exists})", index + 1, dir.display());
        }
        println!(
            "\nA 'loaded' grammar with 'MISSING' highlights means the parser is present but no \
             queries/<lang>/highlights.scm was found in any directory above — the file will open \
             without syntax highlighting. Place the queries in one of those dirs or set \
             KEYDO_RUNTIME."
        );
    }

    Ok(())
}
