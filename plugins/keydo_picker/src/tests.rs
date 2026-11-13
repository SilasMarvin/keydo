use std::any::Any;
use std::any::TypeId;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::Duration;

use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::BufferSource;
use keydo_core::config::EditorConfig;
use keydo_core::context::ExecutionContext;
use keydo_core::dispatch::DispatchBus;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use keydo_core::plugin::deps::ratatui::buffer::Buffer as Cells;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::register_mode;
use keydo_core::test::runtime;
use keydo_core::test::runtime::Stage;
use keydo_core::tui::widget::CurrentWidgetContext;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::ViewContext;
use ropey::Rope;

use crate::MatcherInjector;
use crate::NucleoMatcher;
use crate::PickerConfig;
use crate::PickerItem;
use crate::PickerMatcher;
use crate::PickerRefresh;
use crate::PickerRow;
use crate::PickerSnapshot;
use crate::PickerState;
use crate::PickerWidget;
use crate::PreviewWidget;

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

type Picker = PickerWidget<NucleoMatcher<Item>, Item>;

struct Picking;

register_mode! {
    Picking {
        const ID: &'static str = "keydo_picker.tests.picking";
        const TITLE: &'static str = "Picking";
        const DESCRIPTION: &'static str = "A picker under test";
        type Widget = Picker;
    }
}

fn config() -> PickerConfig<Item> {
    PickerConfig {
        title: String::new(),
        placeholder: String::new(),
        columns: Vec::new(),
        preview: None,
        debounce_ms: 0,
        recreate_injector_on_query_change: false,
    }
}

fn picker() -> Picker {
    PickerWidget::new(config(), None, None, DispatchBus::new(Arc::new(Discard))).0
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
    let dispatch = DispatchBus::new(Arc::new(Discard));
    PickerWidget::with_state(config(), None, None, dispatch, Heard::default()).0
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

/// Lists its one item once a tick has waited for the match, and says the match is still running
/// for its first `running` ticks.
#[derive(Default)]
struct Scripted {
    waited: bool,
    running: usize,
}

struct Nowhere;

impl MatcherInjector<Item> for Nowhere {
    fn push(&self, _entry: Item) {}
}

/// The one item, when it has matched.
struct Matched(bool);

impl PickerSnapshot<Item> for Matched {
    fn matched_item_count(&self) -> usize {
        usize::from(self.0)
    }

    fn get_item(&self, idx: usize) -> Option<Item> {
        (self.0 && idx == 0).then_some(Item { id: 1, name: "one" })
    }
}

impl PickerMatcher<Item> for Scripted {
    fn new(_notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self::default()
    }

    fn snapshot(&self) -> Box<dyn PickerSnapshot<Item> + '_> {
        Box::new(Matched(self.waited))
    }

    fn tick(&mut self, timeout_ms: u64) -> bool {
        self.waited |= timeout_ms > 0;
        let running = self.running > 0;
        self.running = self.running.saturating_sub(1);
        running
    }

    fn restart(&mut self) -> Arc<dyn MatcherInjector<Item>> {
        Arc::new(Nowhere)
    }

    fn injector(&self) -> Arc<dyn MatcherInjector<Item>> {
        Arc::new(Nowhere)
    }

    fn total_item_count(&self) -> usize {
        1
    }

    fn set_query(&mut self, _query: &str) {}
}

/// A picker on a [`Scripted`] matcher, and the refreshes it asks for.
fn scripted() -> (PickerWidget<Scripted, Item>, mpsc::Receiver<()>) {
    let (heard, refreshes) = mpsc::channel();
    let dispatch = DispatchBus::new(Arc::new(Refreshes(Mutex::new(heard))));
    (PickerWidget::new(config(), None, None, dispatch).0, refreshes)
}

#[test]
fn a_refresh_waits_for_the_match_under_way() {
    let mut stage = stage();
    let (mut picker, _refreshes) = scripted();

    stage.handle(|ctx| picker.on_refresh(&(), ctx)).expect("refreshes");

    assert_eq!(picker.selected_item().map(|item| item.id), Some(1));
}

#[test]
fn a_match_that_outlasts_the_wait_is_looked_at_again() {
    let mut stage = stage();
    let (mut picker, refreshes) = scripted();
    picker.matcher.running = 1;

    stage.handle(|ctx| picker.on_refresh(&(), ctx)).expect("refreshes");

    refreshes.recv_timeout(Duration::from_secs(10)).expect("the picker asks to look again");
}

#[test]
fn an_opened_picker_takes_its_own_refreshes() {
    let (heard, refreshes) = mpsc::channel();
    let dispatch = DispatchBus::new(Arc::new(Refreshes(Mutex::new(heard))));
    let (picker, injector) = Picker::new(config(), None, None, dispatch);
    let mut stage = stage();
    stage.handle(|ctx| {
        let mut window = ctx.current_window().expect("a window");
        picker.open::<Picking>(&mut window).expect("the picker opens");
    });
    let listed = |stage: &mut Stage| stage.act(|picker: &mut Picker, _, _| picker.selected_item());

    injector.push(Item { id: 1, name: "one" });

    while listed(&mut stage).is_none() {
        refreshes.recv_timeout(Duration::from_secs(10)).expect("the matcher says it has news");
        assert!(stage.tell::<PickerRefresh>(()), "the picker takes it");
    }
    assert_eq!(listed(&mut stage).map(|item| item.id), Some(1));
}

#[test]
fn a_pushed_item_is_listed_once_the_picker_hears_of_it_with_no_frame_drawn() {
    let (heard, refreshes) = mpsc::channel();
    let dispatch = DispatchBus::new(Arc::new(Refreshes(Mutex::new(heard))));
    let (mut picker, injector) = Picker::new(config(), None, None, dispatch);
    let mut stage = stage();

    injector.push(Item { id: 1, name: "one" });

    // The matcher says when it has news, and again once a match it was not waited for is done.
    while picker.selected_item().is_none() {
        refreshes.recv_timeout(Duration::from_secs(10)).expect("the matcher says it has news");
        stage.handle(|ctx| picker.on_refresh(&(), ctx)).expect("refreshes");
    }
    assert_eq!(picker.selected_item().map(|item| item.id), Some(1));
}

/// Where a preview was last drawn, and where it was seated when it last settled and was last
/// updated.
#[derive(Clone, Default)]
struct Where {
    drawn: Arc<Mutex<Option<Rect>>>,
    seated: Arc<Mutex<Option<Rect>>>,
    updated: Arc<Mutex<Option<Rect>>>,
}

impl PreviewWidget<Item> for Where {
    fn update_selected_item(&mut self, _item: Option<Item>, _query: &str) {}

    fn apply_update(&mut self, ctx: &mut dyn ExecutionContext) {
        *self.updated.lock().expect("updated") = ctx.seat().map(|seat| seat.area);
    }
}

impl Renderable for Where {
    fn render(&self, area: Rect, _: &mut Cells, _: &ViewContext, _: CurrentWidgetContext) {
        *self.drawn.lock().expect("drawn") = Some(area);
    }

    fn settle(&mut self, ctx: &mut dyn ExecutionContext, _: CurrentWidgetContext) {
        *self.seated.lock().expect("seated") = ctx.seat().map(|seat| seat.area);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// A picker previewing into `preview`, on a stage of 60 by 20.
fn previewing(preview: &Where) -> (Picker, Stage) {
    let config = PickerConfig { preview: Some(Box::new(preview.clone())), ..config() };
    let picker = PickerWidget::new(config, None, None, DispatchBus::new(Arc::new(Discard))).0;
    let mut stage = stage();
    stage.resize(60, 20);
    (picker, stage)
}

#[test]
fn a_preview_is_seated_where_the_picker_draws_it() {
    let preview = Where::default();
    let (picker, mut stage) = previewing(&preview);

    stage.handle(|ctx| {
        let mut window = ctx.current_window().expect("a window");
        picker.open::<Picking>(&mut window).expect("the picker opens");
    });
    let seated = *preview.seated.lock().expect("seated");
    assert!(stage.tell::<PickerRefresh>(()), "the picker takes it");
    stage.draw();

    assert!(seated.is_some(), "it is seated before any frame is drawn");
    assert_eq!(seated, *preview.drawn.lock().expect("drawn"));
    assert_eq!(seated, *preview.updated.lock().expect("updated"), "and when it is updated");
}

#[test]
fn the_preview_of_a_floating_picker_is_seated_where_the_picker_draws_it() {
    let preview = Where::default();
    let (mut picker, mut stage) = previewing(&preview);
    picker.set_placement(Box::new(|_, _| Rect::new(4, 2, 40, 12)));

    stage.handle(|ctx| {
        let mut window = ctx.current_window().expect("a window");
        picker.open_floating::<Picking>(&mut window, 10).expect("the picker opens");
    });
    let seated = *preview.seated.lock().expect("seated");
    stage.draw();

    assert!(seated.is_some(), "it is seated before any frame is drawn");
    assert_eq!(seated, *preview.drawn.lock().expect("drawn"));
}
