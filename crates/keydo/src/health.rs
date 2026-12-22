//! What `kdc --health` prints: whether each language's grammar is built and its queries compile.

use std::fmt::Write as _;

use keydo_core::runtime::GlobalRuntime;
use keydo_core::syntax::config::LanguageConfig;

use crate::grammars;

/// One language's row, and what to say about it below the table.
struct Row {
    source: &'static str,
    grammar: &'static str,
    queries: &'static str,
    problems: Vec<String>,
}

fn inspect(runtime: &GlobalRuntime, language: &LanguageConfig) -> Row {
    let mut problems = Vec::new();
    let Some(grammar) = &language.grammar else {
        return Row { source: "NONE", grammar: "NONE", queries: "-", problems };
    };
    let source = match grammars::inspect_source(grammar) {
        Ok(status) => {
            problems.extend(status.problem());
            status.label()
        }
        Err(err) => {
            problems.push(err.to_string());
            "ERROR"
        }
    };
    let grammar = match keydo_loader::grammar::get_language(&grammar.name) {
        Ok(Some(_)) => "LOADED",
        Ok(None) => {
            problems.push("its grammar is not built; run `kdc --grammar --build`".into());
            "MISSING"
        }
        Err(err) => {
            problems.push(err.to_string());
            "ERROR"
        }
    };
    let queries = if grammar != "LOADED" {
        "-"
    } else if language.queries.highlights.as_str().trim().is_empty() {
        problems.push("its highlights query is empty".into());
        "EMPTY"
    } else {
        let languages = runtime.languages();
        let checked = languages
            .language_for_name(language.name().to_owned())
            .map(|id| languages.language(id).check_syntax());
        match checked {
            Some(Err(err)) => {
                problems.push(err.to_string());
                "ERROR"
            }
            _ => "ok",
        }
    };
    Row { source, grammar, queries, problems }
}

pub(crate) fn report(runtime: &GlobalRuntime) -> String {
    let mut table = format!("{:<20} {:<10} {:<10} queries\n", "language", "source", "grammar");
    let _ = writeln!(table, "{:-<20} {:-<10} {:-<10} {:-<10}", "", "", "", "");
    let mut problems = String::new();
    for language in runtime.catalog::<LanguageConfig>().into_iter().flat_map(|all| all.iter()) {
        let name = language.name();
        let row = inspect(runtime, language);
        let _ =
            writeln!(table, "{name:<20} {:<10} {:<10} {}", row.source, row.grammar, row.queries);
        for problem in row.problems {
            let _ = writeln!(problems, "  {name}: {problem}");
        }
    }
    if problems.is_empty() {
        return table;
    }

    let _ = write!(table, "\nProblems:\n{problems}\nGrammars are looked for in:\n");
    for (index, dir) in keydo_loader::runtime_dirs().iter().enumerate() {
        let state = if dir.exists() { "exists" } else { "missing" };
        let dir = dir.join("grammars");
        let _ = writeln!(table, "  {:>2}. {} ({state})", index + 1, dir.display());
    }
    table
}

#[cfg(test)]
mod tests;
