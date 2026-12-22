use std::path::PathBuf;

use snafu::Location;
use snafu::Snafu;
use snafu::location;
use tree_house::tree_sitter::Grammar;

#[cfg(unix)]
const DYLIB_EXTENSION: &str = "so";

#[cfg(windows)]
const DYLIB_EXTENSION: &str = "dll";

#[cfg(target_arch = "wasm32")]
const DYLIB_EXTENSION: &str = "wasm";

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum GrammarRuntimeError {
    #[snafu(display("Failed to load grammar '{name}': {error}"))]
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
    Ok(None)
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
