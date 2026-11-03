//! Reading what a server sent into protocol types, keeping what reads of an answer partly off-spec.

use std::any::type_name;
use std::mem;

use serde::de::DeserializeOwned;
use serde_json::Map;
use serde_json::Value;

/// `value` as a `T`, or `None` for `null` and for what does not read.
pub fn read<T: DeserializeOwned>(value: Value) -> Option<T> {
    if value.is_null() {
        return None;
    }
    serde_json::from_value(value)
        .inspect_err(|err| tracing::warn!("dropped an unreadable {}: {err}", type_name::<T>()))
        .ok()
}

/// `value` as a `T` whose list under `key` is left empty, and that list read item by item, so
/// one item that does not read costs only itself.
pub fn with_items<T: DeserializeOwned, I: DeserializeOwned>(
    mut value: Value,
    key: &str,
) -> Option<(T, Vec<I>)> {
    let list = value
        .get_mut(key)
        .filter(|list| list.is_array())
        .map(|list| mem::replace(list, Value::Array(Vec::new())));
    let whole = read(value)?;
    Some((whole, list.and_then(items).unwrap_or_default()))
}

/// Each item of the list `value` that reads as a `T`, dropping the others. `null` is an empty list,
/// and anything else that is not a list is `None` and logged.
pub fn items<T: DeserializeOwned>(value: Value) -> Option<Vec<T>> {
    match value {
        Value::Array(items) => Some(items.into_iter().filter_map(item).collect()),
        Value::Null => Some(Vec::new()),
        _ => {
            tracing::warn!("unreadable {} list: not a list", type_name::<T>());
            None
        }
    }
}

/// One item of a list as a `T`, or `None` when it does not read.
pub fn item<T: DeserializeOwned>(value: Value) -> Option<T> {
    serde_json::from_value(value)
        .inspect_err(|err| tracing::debug!("dropped an unreadable {}: {err}", type_name::<T>()))
        .ok()
}

/// `value` as a `T` whose fields are all optional, leaving out what of each field does not read.
pub fn pruned<T: DeserializeOwned + Default>(value: Value) -> T {
    if let Ok(whole) = T::deserialize(&value) {
        return whole;
    }
    let Value::Object(fields) = value else { return T::default() };
    let mut kept = Map::new();
    for (key, field) in fields {
        match salvaged::<T>(&key, field) {
            Some(field) => {
                kept.insert(key, field);
            }
            None => tracing::warn!("dropped unreadable `{key}` from a {}", type_name::<T>()),
        }
    }
    serde_json::from_value(Value::Object(kept)).unwrap_or_default()
}

/// `field` as `T` reads it under `key`, less the one entry that stops it reading, if one does.
fn salvaged<T: DeserializeOwned>(key: &str, field: Value) -> Option<Value> {
    let reads = |field: &Value| {
        let alone = Map::from_iter([(key.to_string(), field.clone())]);
        serde_json::from_value::<T>(Value::Object(alone)).is_ok()
    };
    if reads(&field) {
        return Some(field);
    }
    let Value::Object(entries) = &field else { return None };
    entries.keys().find_map(|entry| {
        let mut fewer = entries.clone();
        fewer.remove(entry);
        let fewer = Value::Object(fewer);
        reads(&fewer).then(|| {
            tracing::warn!("dropped unreadable `{key}.{entry}` from a {}", type_name::<T>());
            fewer
        })
    })
}

#[cfg(test)]
mod tests {
    use gen_lsp_types::Position;
    use gen_lsp_types::PublishDiagnosticsParams;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_list_that_is_not_one_is_left_to_refuse_the_message() {
        let read = with_items::<PublishDiagnosticsParams, Position>(
            json!({ "uri": "file:///w/a.rs", "diagnostics": null }),
            "diagnostics",
        );

        assert!(read.is_none(), "not read as a publish of nothing");
    }
}
