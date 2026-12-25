//! What `kdc --health` prints: whether each language's grammar is built and its queries compile.

use std::fmt::Write as _;
use std::iter;
use std::num::NonZero;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::thread;

use keydo_core::catalog::Catalog;
use keydo_core::catalog::CatalogError;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::syntax::config::LanguageConfig;
use keydo_core::syntax::grammar::get_language;
use keydo_stdx::error::with_causes;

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
            problems.extend(status.problem(language.name()));
            status.label()
        }
        Err(err) => {
            problems.push(with_causes(&err));
            "ERROR"
        }
    };
    let grammar = match get_language(&grammar.name) {
        Ok(Some(_)) => "LOADED",
        Ok(None) => "MISSING",
        Err(err) => {
            problems.push(with_causes(&err));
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
                problems.push(with_causes(&err));
                "ERROR"
            }
            _ => "ok",
        }
    };
    Row { source, grammar, queries, problems }
}

/// The report on the languages `names`, or on every language when `names` is empty.
pub(crate) fn report(runtime: &GlobalRuntime, names: &[String]) -> Result<String, CatalogError> {
    let catalog = runtime.catalog::<LanguageConfig>();
    let languages: Vec<_> = if names.is_empty() {
        catalog.into_iter().flat_map(Catalog::iter).collect()
    } else {
        let named = names.iter().filter_map(|name| Some(catalog?.get(name)));
        named.collect::<Result<_, _>>()?
    };
    let mut table = format!("{:<22} {:<10} {:<10} queries\n", "language", "source", "grammar");
    let _ = writeln!(table, "{:-<22} {:-<10} {:-<10} {:-<10}", "", "", "", "");
    let mut problems = String::new();
    let mut unbuilt = 0;
    for (language, row) in languages.iter().zip(inspect_all(runtime, &languages)) {
        let name = language.name();
        let _ =
            writeln!(table, "{name:<22} {:<10} {:<10} {}", row.source, row.grammar, row.queries);
        unbuilt += usize::from(row.grammar == "MISSING");
        for problem in row.problems {
            let _ = writeln!(problems, "  {name}: {problem}");
        }
    }
    if unbuilt > 0 {
        let _ = writeln!(
            table,
            "\n{unbuilt} languages are drawn as plain text until their grammars are built. For the \
             ones you use, run\n  kdc --grammar --fetch LANGUAGE...\n  kdc --grammar --build LANGUAGE..."
        );
    }
    if problems.is_empty() {
        return Ok(table);
    }

    let _ = write!(table, "\nProblems:\n{problems}\nGrammars are looked for in:\n");
    for (index, dir) in keydo_loader::runtime_dirs().iter().enumerate() {
        let state = if dir.exists() { "exists" } else { "missing" };
        let dir = dir.join("grammars");
        let _ = writeln!(table, "  {:>2}. {} ({state})", index + 1, dir.display());
    }
    Ok(table)
}

/// A row for each of `languages`, in order. Compiling the queries of hundreds takes a while, so
/// every core takes a share.
fn inspect_all(runtime: &GlobalRuntime, languages: &[&LanguageConfig]) -> Vec<Row> {
    let threads = thread::available_parallelism().map_or(1, NonZero::get);
    let next = AtomicUsize::new(0);
    let mut rows: Vec<(usize, Row)> = thread::scope(|scope| {
        let work = || {
            let taken = iter::repeat_with(|| next.fetch_add(1, Ordering::Relaxed));
            taken
                .map_while(|at| Some((at, inspect(runtime, languages.get(at)?))))
                .collect::<Vec<_>>()
        };
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        workers.into_iter().flat_map(|worker| worker.join().expect("inspecting")).collect()
    });
    rows.sort_by_key(|(at, _)| *at);
    rows.into_iter().map(|(_, row)| row).collect()
}

#[cfg(test)]
mod tests;
