use snafu::Snafu;
use toml::Value;

#[derive(Debug, Snafu)]
pub enum HealthError {
    #[snafu(transparent)]
    Config { source: keydo_loader::config::ConfigError },
}

// TODO: Put a toml deserializable struct here that has grammar and langauge configuration if we
// don't put one elsewhere.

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

    println!("{:<24} {:<12} {:<10}", "language", "grammar", "built");
    println!("{:-<24} {:-<12} {:-<10}", "", "", "");

    for entry in languages {
        let id = entry
            .get("language_id")
            .and_then(Value::as_str)
            .or_else(|| entry.get("name").and_then(Value::as_str))
            .unwrap_or("<unknown>");
        let has_grammar = grammar_names.contains(id);
        let built = if has_grammar {
            keydo_loader::grammar::runtime::grammar_library_path(id).exists()
        } else {
            false
        };

        println!(
            "{:<24} {:<12} {:<10}",
            id,
            if has_grammar { "yes" } else { "no" },
            if built { "yes" } else { "no" }
        );
    }

    Ok(())
}
