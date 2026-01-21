use snafu::Snafu;

#[derive(Debug, Snafu)]
pub enum GrammarError {
    #[snafu(transparent)]
    Filler { source: keydo_loader::grammar::tools::GrammarToolsError },
}

pub fn fetch() -> Result<(), GrammarError> {
    Ok(keydo_loader::grammar::tools::fetch_grammars()?)
}

pub fn build(target: Option<String>) -> Result<(), GrammarError> {
    Ok(keydo_loader::grammar::tools::build_grammars(target)?)
}
