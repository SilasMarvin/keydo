use snafu::Snafu;

#[derive(Debug, Snafu)]
pub enum GrammarError {
    #[snafu(transparent)]
    Filler { source: keydo_loader::grammar::GrammarError },
}

pub fn fetch() -> Result<(), GrammarError> {
    Ok(keydo_loader::grammar::fetch_grammars()?)
}

pub fn build(target: Option<String>) -> Result<(), GrammarError> {
    Ok(keydo_loader::grammar::build_grammars(target)?)
}
