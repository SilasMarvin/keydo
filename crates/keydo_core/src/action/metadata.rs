use std::any::TypeId;
use std::sync::Arc;

use snafu::IntoError;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;

use crate::Tendril;
use crate::action::ActionParams;

#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct ActionMetadata {
    pub title: Tendril,
    pub description: Tendril,
    pub category: Tendril,
}

impl ActionMetadata {
    pub fn from_action<A: crate::action::Action>() -> Self {
        let title = A::TITLE.trim();
        let description = A::DESCRIPTION.trim();
        let category = A::CATEGORY.trim();

        Self { title: title.into(), description: description.into(), category: category.into() }
    }
}

#[derive(Snafu, Debug)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum ActionParamsError {
    #[snafu(display("Could not parse the arguments to `{action}`"))]
    #[non_exhaustive]
    Parse {
        action: &'static str,
        #[snafu(implicit)]
        location: Location,
        #[snafu(source(from(anyhow::Error, anyhow::Error::into_boxed_dyn_error)))]
        source: Box<dyn std::error::Error + Send + Sync + 'static>,
    },

    /// Asked for `--help` or `--version`, which is clap's rendered text and not a failure.
    #[snafu(display("{text}"))]
    #[non_exhaustive]
    Help { text: String },

    #[snafu(display("Could not decode the arguments to `{action}`"))]
    #[non_exhaustive]
    Decode {
        action: &'static str,
        #[snafu(implicit)]
        location: Location,
        source: serde_json::Error,
    },
}

pub(crate) fn parse_params_for_action<A: crate::action::Action>(
    argv: &[String],
) -> Result<crate::keymap::ParamsSource, ActionParamsError> {
    let params = <A::Params as ActionParams>::parse(argv).map_err(|err| refused::<A>(err))?;
    if TypeId::of::<A::Params>() == TypeId::of::<()>() {
        return Ok(crate::keymap::ParamsSource::Unit);
    }
    Ok(crate::keymap::ParamsSource::Static(std::sync::Arc::new(params)))
}

/// `err` as a failure to parse, unless it is clap answering `--help` or `--version`.
fn refused<A: crate::action::Action>(err: anyhow::Error) -> ActionParamsError {
    use clap::error::ErrorKind;
    match err.downcast_ref::<clap::Error>() {
        Some(asked)
            if matches!(asked.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) =>
        {
            ActionParamsError::Help { text: asked.render().to_string() }
        }
        _ => ParseSnafu { action: A::ID }.into_error(err),
    }
}

pub(crate) fn decode_params_for_action<A: crate::action::Action>(
    value: serde_json::Value,
) -> Result<crate::keymap::ParamsSource, ActionParamsError> {
    if TypeId::of::<A::Params>() == TypeId::of::<()>() {
        let _: () = serde_json::from_value(value).context(DecodeSnafu { action: A::ID })?;
        return Ok(crate::keymap::ParamsSource::Unit);
    }

    let params: A::Params = serde_json::from_value(value).context(DecodeSnafu { action: A::ID })?;
    Ok(crate::keymap::ParamsSource::Static(Arc::new(params)))
}
