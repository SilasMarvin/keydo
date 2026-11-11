use std::any::TypeId;
use std::sync::Arc;

use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;

use crate::Tendril;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ActionId(pub &'static str);

impl ActionId {
    pub const fn new(id: &'static str) -> Self {
        Self(id)
    }

    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl std::borrow::Borrow<str> for ActionId {
    fn borrow(&self) -> &str {
        self.0
    }
}

#[derive(Debug, Clone, Default)]
pub struct ActionMetadata {
    pub title: Tendril,
    pub description: Tendril,
    pub category: Tendril,
}

impl ActionMetadata {
    pub fn from_action<A: crate::action::KeydoAction>() -> Self {
        let title = A::TITLE.trim();
        let description = A::DESCRIPTION.trim();
        let category = A::CATEGORY.trim();

        Self { title: title.into(), description: description.into(), category: category.into() }
    }
}

#[derive(Snafu, Debug)]
#[snafu(visibility(pub))]
pub enum ActionParamsError {
    #[snafu(display("Failed to parse action params: {source}"))]
    Parse {
        #[snafu(implicit)]
        location: Location,
        #[snafu(source(from(anyhow::Error, anyhow::Error::into_boxed_dyn_error)))]
        source: Box<dyn std::error::Error + Send + Sync + 'static>,
    },

    #[snafu(display("Failed to decode action params: {source}"))]
    Decode {
        #[snafu(implicit)]
        location: Location,
        source: serde_json::Error,
    },
}

pub fn parse_params_for_action<A: crate::action::KeydoAction>(
    argv: &[String],
) -> Result<crate::keymap::ParamsSource, ActionParamsError> {
    if TypeId::of::<A::Params>() == TypeId::of::<()>() {
        let _ = A::parse_args(argv).context(ParseSnafu)?;
        return Ok(crate::keymap::ParamsSource::Unit);
    }

    let params = A::parse_args(argv).context(ParseSnafu)?;
    Ok(crate::keymap::ParamsSource::Static(std::sync::Arc::new(params)))
}

/// Reads the command line of an action that takes no arguments.
pub(crate) fn parse_no_params(
    argv: &[String],
) -> Result<crate::keymap::ParamsSource, ActionParamsError> {
    <() as crate::action::ActionParams>::parse(argv).context(ParseSnafu)?;
    Ok(crate::keymap::ParamsSource::Unit)
}

/// Reads the encoded params of an action that takes none.
pub(crate) fn decode_no_params(
    value: serde_json::Value,
) -> Result<crate::keymap::ParamsSource, ActionParamsError> {
    serde_json::from_value::<()>(value).context(DecodeSnafu)?;
    Ok(crate::keymap::ParamsSource::Unit)
}

pub fn decode_params_for_action<A: crate::action::KeydoAction>(
    value: serde_json::Value,
) -> Result<crate::keymap::ParamsSource, ActionParamsError> {
    if TypeId::of::<A::Params>() == TypeId::of::<()>() {
        let _: () = serde_json::from_value(value).context(DecodeSnafu)?;
        return Ok(crate::keymap::ParamsSource::Unit);
    }

    let params: A::Params = serde_json::from_value(value).context(DecodeSnafu)?;
    Ok(crate::keymap::ParamsSource::Static(Arc::new(params)))
}
