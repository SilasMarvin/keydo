use std::path::PathBuf;

use snafu::Location;
use snafu::Snafu;
use snafu::location;
use tree_house::tree_sitter::Grammar;

use super::DYLIB_EXTENSION;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum GrammarRuntimeError {
    #[snafu(display("Failed to load grammar '{name}'"))]
    LoadGrammar {
        name: String,
        error: String,
        #[snafu(implicit)]
        location: Location,
    },
}

type Result<T> = std::result::Result<T, GrammarRuntimeError>;

#[cfg(target_arch = "wasm32")]
pub fn get_language(_name: &str) -> Result<Option<Grammar>> {
    unimplemented!()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn get_language(name: &str) -> Result<Option<Grammar>> {
    let mut rel_library_path = PathBuf::new().join("grammars").join(name);
    rel_library_path.set_extension(DYLIB_EXTENSION);
    let Some(library_path) = crate::find_runtime_file(&rel_library_path) else {
        return Ok(None);
    };
    let grammar = unsafe { Grammar::new(name, &library_path) }.map_err(|err| {
        GrammarRuntimeError::LoadGrammar {
            name: name.to_string(),
            error: err.to_string(),
            location: location!(),
        }
    })?;
    Ok(Some(grammar))
}

pub fn grammar_library_path(name: &str) -> PathBuf {
    let mut path = crate::config::cache_runtime_dir().join("grammars").join(name);
    path.set_extension(DYLIB_EXTENSION);
    path
}

/// Gives the contents of a file from a language's `runtime/queries/<lang>`
/// directory
pub fn load_runtime_file(language: &str, filename: &str) -> std::io::Result<String> {
    let path = crate::runtime_file(PathBuf::new().join("queries").join(language).join(filename));
    std::fs::read_to_string(path)
}
