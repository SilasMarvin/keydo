use std::any::Any;
use std::any::TypeId;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::Duration;

use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::BufferSource;
use keydo_core::config::EditorConfig;
use keydo_core::dispatch::DispatchBus;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use keydo_core::test::runtime;
use keydo_core::test::runtime::Stage;
use ropey::Rope;

use crate::NucleoMatcher;
use crate::PickerConfig;
use crate::PickerItem;
use crate::PickerRefresh;
use crate::PickerRow;
use crate::PickerState;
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

#[test]
fn selecting_an_item_moves_the_selection_to_it() {
    let mut picker = picker();
    picker.replace_items(items(&[(1, "a"), (2, "b"), (3, "c")]), |item| item.id);

    picker.select(|item| item.id == 3);

    assert_eq!(picker.selected_item(), Some(Item { id: 3, name: "c" }));
}

#[test]
fn selecting_an_item_not_listed_keeps_the_selection() {
    let mut picker = picker();
    picker.replace_items(items(&[(1, "a"), (2, "b")]), |item| item.id);
    picker.selected_index = 1;

    picker.select(|item| item.id == 9);

    assert_eq!(picker.selected_item(), Some(Item { id: 2, name: "b" }));
}

/// Keeps the id of each item the picker said was selected.
#[derive(Default)]
struct Heard(Vec<Option<u32>>);

impl PickerState<Item> for Heard {
    fn selected(&mut self, item: Option<&Item>) {
        self.0.push(item.map(|item| item.id));
    }
}

fn hearing_picker() -> PickerWidget<NucleoMatcher<Item>, Item, Heard> {
    let config = PickerConfig {
        title: String::new(),
        placeholder: String::new(),
        columns: Vec::new(),
        preview: None,
        debounce_ms: 0,
        recreate_injector_on_query_change: false,
    };
    let dispatch = DispatchBus::new(Arc::new(Discard));
    PickerWidget::with_state(config, None, None, dispatch, Heard::default()).0
}

fn stage() -> Stage {
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "picker".into() },
        Rope::from_str("text\n"),
        None,
    );
    Stage::new(runtime::env(EditorConfig::default()), buffer, Arc::new(Discard))
}

#[test]
fn the_state_hears_each_change_of_selection_once() {
    let mut stage = stage();
    let mut picker = hearing_picker();
    picker.replace_items(items(&[(1, "a"), (2, "b"), (3, "c")]), |item| item.id);

    stage.handle(|ctx| picker.on_refresh(&(), ctx)).expect("refreshes");
    picker.select(|item| item.id == 3);
    stage.handle(|ctx| picker.on_refresh(&(), ctx)).expect("refreshes");
    stage.handle(|ctx| picker.on_refresh(&(), ctx)).expect("refreshes");

    assert_eq!(picker.state().0, [Some(1), Some(3)]);
}

/// Passes each `PickerRefresh` it is sent on to whoever is waiting for one.
struct Refreshes(Mutex<mpsc::Sender<()>>);

impl DispatchSink for Refreshes {
    fn dispatch(&self, message: DispatchMessage) {
        if let DispatchMessage::Event(event) = message
            && event.event_type == TypeId::of::<PickerRefresh>()
        {
            self.0.lock().expect("sender").send(()).ok();
        }
    }
}

#[test]
fn a_pushed_item_is_listed_once_the_picker_hears_of_it_with_no_frame_drawn() {
    let config = PickerConfig {
        title: String::new(),
        placeholder: String::new(),
        columns: Vec::new(),
        preview: None,
        debounce_ms: 0,
        recreate_injector_on_query_change: false,
    };
    let (heard, refreshes) = mpsc::channel();
    let dispatch = DispatchBus::new(Arc::new(Refreshes(Mutex::new(heard))));
    let (mut picker, injector) =
        PickerWidget::<NucleoMatcher<Item>, Item>::new(config, None, None, dispatch);
    let mut stage = stage();

    injector.push(Item { id: 1, name: "one" });

    // The matcher says when it has news, and again once a match it was not waited for is done.
    while picker.selected_item().is_none() {
        refreshes.recv_timeout(Duration::from_secs(10)).expect("the matcher says it has news");
        stage.handle(|ctx| picker.on_refresh(&(), ctx)).expect("refreshes");
    }
    assert_eq!(picker.selected_item().map(|item| item.id), Some(1));
}
