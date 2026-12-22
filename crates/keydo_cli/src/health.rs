use keydo_loader::assets;
use keydo_loader::assets::QuerySource;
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
    /// No build was requested for this language.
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
        let parser_name = entry.get("grammar").and_then(Value::as_str).unwrap_or(name);

        // use-grammars filters builds. The editor still loads installed parsers.
        let grammar = match keydo_loader::grammar::runtime::get_language(parser_name) {
            Ok(Some(_)) => GrammarStatus::Loaded,
            Ok(None) if grammars_by_name.contains_key(parser_name) => GrammarStatus::Missing,
            Ok(None) => GrammarStatus::NotConfigured,
            Err(err) => GrammarStatus::Error(err.to_string()),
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

        let highlights = assets::query_source(name, "highlights.scm");
        if matches!(grammar, GrammarStatus::Loaded)
            && !matches!(highlights, Ok(QuerySource::Bundled | QuerySource::File))
        {
            needs_help = true;
        }
        let highlights = match highlights {
            Ok(QuerySource::Bundled) => "bundled",
            Ok(QuerySource::File) => "file",
            Ok(QuerySource::Empty) => "EMPTY",
            Ok(QuerySource::Missing) => "MISSING",
            Ok(_) => "UNKNOWN",
            Err(err) => {
                inspect_errors.push((format!("{name} highlights"), err.to_string()));
                "ERROR"
            }
        };
        if matches!(grammar, GrammarStatus::Missing | GrammarStatus::Error(_)) {
            needs_help = true;
        }
        if source_actionable {
            source_warnings.push((name.to_string(), source_label.to_string()));
        }
        if let GrammarStatus::Error(err) = &grammar {
            load_errors.push((name.to_string(), err.clone()));
        }

        println!("{:<20} {:<10} {:<10} {:<12}", name, source_label, grammar.label(), highlights);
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
        println!("\nInspection errors:");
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
            "\nKeydo looks for queries/<lang>/highlights.scm in these directories before using \
             the bundled query. An empty file disables highlights.\n\
             For missing or stale grammar sources, run `kdc --grammar --fetch` and then \
             `kdc --grammar --build`."
        );
    }

    Ok(())
}
