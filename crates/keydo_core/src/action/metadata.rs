use std::any::TypeId;
use std::sync::Arc;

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
    pub title: Option<Tendril>,
    pub description: Option<Tendril>,
    pub category: Option<Tendril>,
}

impl ActionMetadata {
    pub fn from_action<A: crate::action::KeydoAction>() -> Self {
        let title = A::TITLE.trim();
        let description = A::DESCRIPTION.trim();
        let category = A::CATEGORY.trim();

        Self {
            title: (!title.is_empty()).then(|| title.into()),
            description: (!description.is_empty()).then(|| description.into()),
            category: (!category.is_empty()).then(|| category.into()),
        }
    }
}

pub fn parse_params_for_action<A: crate::action::KeydoAction>(
    argv: &[String],
) -> anyhow::Result<crate::keymap::ParamsSource> {
    if TypeId::of::<A::Params>() == TypeId::of::<()>() {
        let _ = A::parse_args(&argv)?;
        return Ok(crate::keymap::ParamsSource::Unit);
    }

    let params = A::parse_args(&argv)?;
    Ok(crate::keymap::ParamsSource::Static(std::sync::Arc::new(params)))
}

pub fn decode_params_for_action<A: crate::action::KeydoAction>(
    value: serde_json::Value,
) -> anyhow::Result<crate::keymap::ParamsSource> {
    if TypeId::of::<A::Params>() == TypeId::of::<()>() {
        let _: () = serde_json::from_value(value)?;
        return Ok(crate::keymap::ParamsSource::Unit);
    }

    let params: A::Params = serde_json::from_value(value)?;
    Ok(crate::keymap::ParamsSource::Static(Arc::new(params)))
}
