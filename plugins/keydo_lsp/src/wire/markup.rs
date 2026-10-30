//! The forms a server writes prose in.

use serde::Deserialize;
use serde_json::Value;

/// The `MarkupContent` wire shape.
#[derive(Debug, Deserialize)]
struct Markup {
    value: String,
}

/// The text of a `MarkupContent`, a bare string, or the deprecated `MarkedString` forms.
pub(crate) fn markup_text(contents: &Value) -> Option<String> {
    match contents {
        Value::String(text) => Some(text.clone()),
        // Either MarkupContent or the deprecated `{ language, value }`; both have `value`.
        Value::Object(_) => Some(Markup::deserialize(contents).ok()?.value),
        Value::Array(items) => Some(
            items
                .iter()
                .filter_map(|item| match item {
                    Value::String(text) => Some(text.clone()),
                    Value::Object(_) => Markup::deserialize(item).ok().map(|markup| markup.value),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        _ => None,
    }
}
