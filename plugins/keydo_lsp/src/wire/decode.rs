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
    Some((whole, list.map(items).unwrap_or_default()))
}

/// Each item of the list `value` that reads as a `T`, dropping the others; nothing for a non-list.
pub fn items<T: DeserializeOwned>(value: Value) -> Vec<T> {
    let Value::Array(items) = value else { return Vec::new() };
    items.into_iter().filter_map(item).collect()
}

/// One item of a list as a `T`, or `None` when it does not read.
pub fn item<T: DeserializeOwned>(value: Value) -> Option<T> {
    serde_json::from_value(value)
        .inspect_err(|err| tracing::debug!("dropped an unreadable {}: {err}", type_name::<T>()))
        .ok()
}

/// `value` as a `T` whose fields are all optional, leaving out what of each field does not read.
pub fn pruned<T: DeserializeOwned + Default>(value: Value) -> T {
    let Value::Object(fields) = value else { return T::default() };
    if let Ok(whole) = serde_json::from_value(Value::Object(fields.clone())) {
        return whole;
    }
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
    use gen_lsp_types::Range;
    use gen_lsp_types::ServerCapabilities;
    use gen_lsp_types::TextDocumentSync;
    use gen_lsp_types::TextDocumentSyncKind;
    use serde_json::json;

    use super::*;

    #[test]
    fn null_and_what_does_not_read_are_nothing() {
        assert_eq!(
            read::<Position>(json!({ "line": 1, "character": 2 })),
            Some(Position::new(1, 2))
        );
        assert_eq!(read::<Position>(Value::Null), None);
        assert_eq!(read::<Position>(json!({ "line": "one" })), None);
    }

    #[test]
    fn an_unreadable_item_is_dropped_and_the_rest_kept() {
        let positions: Vec<Position> = items(json!([
            { "line": 1, "character": 2 },
            { "line": "one" },
            { "line": 3, "character": 4 },
        ]));

        assert_eq!(positions, [Position::new(1, 2), Position::new(3, 4)]);
    }

    #[test]
    fn a_list_inside_is_read_item_by_item() {
        let (range, positions): (Range, Vec<Position>) = with_items(
            json!({
                "start": { "line": 0, "character": 0 },
                "end": { "line": 0, "character": 1 },
                "positions": [{ "line": 1, "character": 2 }, { "line": "one" }],
            }),
            "positions",
        )
        .expect("the rest reads");

        assert_eq!(range.end, Position::new(0, 1));
        assert_eq!(positions, [Position::new(1, 2)]);
    }

    #[test]
    fn a_list_that_is_not_one_is_left_to_refuse_the_message() {
        let read = with_items::<PublishDiagnosticsParams, Position>(
            json!({ "uri": "file:///w/a.rs", "diagnostics": null }),
            "diagnostics",
        );

        assert!(read.is_none(), "not read as a publish of nothing");
    }

    #[test]
    fn something_other_than_a_list_has_no_items() {
        assert!(items::<Position>(json!({ "line": 1, "character": 2 })).is_empty());
    }

    #[test]
    fn an_unreadable_field_is_left_out_and_the_rest_kept() {
        let capabilities: ServerCapabilities = pruned(json!({
            "hoverProvider": true,
            "definitionProvider": "yes please",
        }));

        assert!(capabilities.hover_provider.is_some());
        assert!(capabilities.definition_provider.is_none());
    }

    #[test]
    fn a_field_keeps_what_reads_when_one_entry_of_it_does_not() {
        let capabilities: ServerCapabilities = pruned(json!({
            "textDocumentSync": { "change": 0, "openClose": false, "save": { "includeText": "yes" } },
        }));

        let Some(TextDocumentSync::Options(sync)) = capabilities.text_document_sync else {
            panic!("the sync options are kept");
        };
        assert_eq!(sync.change, Some(TextDocumentSyncKind::None));
        assert_eq!(sync.open_close, Some(false));
        assert!(sync.save.is_none());
    }

    #[test]
    fn something_other_than_an_object_is_the_default() {
        let capabilities: ServerCapabilities = pruned(json!(7));

        assert_eq!(capabilities, ServerCapabilities::default());
    }
}
