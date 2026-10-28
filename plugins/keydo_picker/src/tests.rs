use std::any::Any;
use std::sync::Arc;

use keydo_core::dispatch::DispatchBus;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;

use crate::NucleoMatcher;
use crate::PickerConfig;
use crate::PickerItem;
use crate::PickerRow;
use crate::PickerWidget;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    id: u32,
    name: &'static str,
}

impl PickerItem for Item {
    fn filter_text(&self) -> String {
        self.name.into()
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new().cell(self.name)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct Discard;

impl DispatchSink for Discard {
    fn dispatch(&self, _message: DispatchMessage) {}
}

fn picker() -> PickerWidget<NucleoMatcher<Item>, Item> {
    let config = PickerConfig {
        title: String::new(),
        placeholder: String::new(),
        columns: Vec::new(),
        preview: None,
        debounce_ms: 0,
        recreate_injector_on_query_change: false,
    };
    PickerWidget::new(config, None, None, DispatchBus::new(Arc::new(Discard))).0
}

fn items(names: &[(u32, &'static str)]) -> Vec<Item> {
    names.iter().map(|&(id, name)| Item { id, name }).collect()
}

#[test]
fn replacing_the_items_keeps_the_selected_one_selected() {
    let mut picker = picker();
    picker.replace_items(items(&[(1, "a"), (2, "b"), (3, "c")]), |item| item.id);
    picker.selected_index = 1;

    picker.replace_items(items(&[(1, "a"), (4, "added"), (2, "b2"), (3, "c")]), |item| item.id);

    assert_eq!(picker.selected_item(), Some(Item { id: 2, name: "b2" }));
}

#[test]
fn replacing_the_items_without_the_selected_one_keeps_its_row() {
    let mut picker = picker();
    picker.replace_items(items(&[(1, "a"), (2, "b"), (3, "c")]), |item| item.id);
    picker.selected_index = 2;

    picker.replace_items(items(&[(1, "a"), (2, "b")]), |item| item.id);

    assert_eq!(picker.selected_index, 1, "clamped to the last row");
    assert_eq!(picker.selected_item(), Some(Item { id: 2, name: "b" }));
}
