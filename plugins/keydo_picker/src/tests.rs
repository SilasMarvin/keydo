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
use keydo_core::test::runtime::Timers;
use keydo_core::tui::widget::ViewContext;
use keydo_core::window::WindowId;
use ropey::Rope;

use crate::MatcherInjector;
use crate::NoOpMatcher;
use crate::NucleoMatcher;
use crate::PickerConfig;
use crate::PickerInjector;
use crate::PickerItem;
use crate::PickerMatcher;
use crate::PickerRefresh;
use crate::PickerRow;
use crate::PickerSnapshot;
use crate::PickerState;
use crate::PickerWidget;
use crate::PreviewWidget;
use crate::QueryChangeCallback;

/// The window the pickers under test are told they are shown in.
const WINDOW: WindowId = 7;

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

    stage.handle(|ctx| picker.on_refresh(&WINDOW, ctx)).expect("refreshes");
    picker.select(|item| item.id == 3);
    stage.handle(|ctx| picker.on_refresh(&WINDOW, ctx)).expect("refreshes");
    stage.handle(|ctx| picker.on_refresh(&WINDOW, ctx)).expect("refreshes");

    assert_eq!(picker.state().0, [Some(1), Some(3)]);
}

/// Passes the window of each `PickerRefresh` it is sent on to whoever is waiting for one.
struct Refreshes(Mutex<mpsc::Sender<WindowId>>);

impl DispatchSink for Refreshes {
    fn dispatch(&self, message: DispatchMessage) {
        match message {
            DispatchMessage::Event(event) if event.event_type == TypeId::of::<PickerRefresh>() => {
                let window = event.payload.downcast_ref().expect("the window to refresh");
                self.0.lock().expect("sender").send(*window).ok();
            }
            DispatchMessage::Later(_) => unreachable!("the `Timers` around it holds the timers"),
            _ => {}
        }
    }
}

/// The refreshes a picker under test has asked for, and its timers, fired by hand.
struct Sent {
    refreshes: mpsc::Receiver<WindowId>,
    timers: Arc<Timers>,
}

fn sending() -> (DispatchBus, Sent) {
    let (heard, refreshes) = mpsc::channel();
    let timers = Arc::new(Timers::new(Arc::new(Refreshes(Mutex::new(heard)))));
    (DispatchBus::new(timers.clone()), Sent { refreshes, timers })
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

/// A picker shown in [`WINDOW`], what pushes to it, and what it sends from here on.
fn shown<M: PickerMatcher<Item>>(
    config: PickerConfig<Item>,
    on_query_change: Option<QueryChangeCallback<Item>>,
) -> (PickerWidget<M, Item>, PickerInjector<Item>, Sent) {
    let (dispatch, sent) = sending();
    let (picker, injector) = PickerWidget::new(config, None, on_query_change, dispatch);
    picker.refresh.shown_in(WINDOW);
    sent.refreshes.try_recv().expect("showing it refreshes it");
    (picker, injector, sent)
}

/// A picker on a [`Scripted`] matcher, and what it sends.
fn scripted() -> (PickerWidget<Scripted, Item>, Sent) {
    let (picker, _, sent) = shown(config(), None);
    (picker, sent)
}

#[test]
fn a_refresh_waits_for_the_match_under_way() {
    let mut stage = stage();
    let (mut picker, _sent) = scripted();

    stage.handle(|ctx| picker.on_refresh(&WINDOW, ctx)).expect("refreshes");

    assert_eq!(picker.selected_item().map(|item| item.id), Some(1));
}

#[test]
fn a_match_that_outlasts_the_wait_is_looked_at_again() {
    let mut stage = stage();
    let (mut picker, sent) = scripted();
    picker.matcher.running = 1;

    stage.handle(|ctx| picker.on_refresh(&WINDOW, ctx)).expect("refreshes");
    assert!(sent.refreshes.try_recv().is_err(), "not before the recheck is due");

    assert_eq!(sent.timers.fire(), 1);
    assert_eq!(sent.refreshes.try_recv(), Ok(WINDOW), "the picker asks to look again");
}

#[test]
fn a_match_found_finished_is_not_looked_at_again() {
    let mut stage = stage();
    let (mut picker, sent) = scripted();
    picker.matcher.running = 1;
    stage.handle(|ctx| picker.on_refresh(&WINDOW, ctx)).expect("refreshes");

    stage.handle(|ctx| picker.on_refresh(&WINDOW, ctx)).expect("refreshes");

    assert_eq!(sent.timers.fire(), 0, "the recheck the running match armed is cancelled");
}

#[test]
fn an_opened_picker_takes_its_own_refreshes() {
    let (dispatch, Sent { refreshes, .. }) = sending();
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
        assert!(stage.tell::<PickerRefresh>(WINDOW), "the picker takes it");
    }
    assert_eq!(listed(&mut stage).map(|item| item.id), Some(1));
}

#[test]
fn a_picker_asks_for_nothing_until_it_is_shown_and_then_asks_its_own_window() {
    let (dispatch, Sent { refreshes, .. }) = sending();
    let (mut picker, _) = Picker::new(config(), None, None, dispatch);
    let mut stage = stage();
    let window = stage.window().id;

    picker.replace_items(items(&[(1, "a"), (2, "b")]), |item| item.id);
    assert!(refreshes.try_recv().is_err(), "it is not shown yet");

    stage.handle(|ctx| {
        let mut window = ctx.current_window().expect("a window");
        picker.open::<Picking>(&mut window).expect("the picker opens");
    });
    assert_eq!(refreshes.try_recv(), Ok(window), "showing it refreshes it, in its window");
}

#[test]
fn a_pushed_item_is_listed_once_the_picker_hears_of_it_with_no_frame_drawn() {
    let (mut picker, injector, sent) = shown::<NucleoMatcher<Item>>(config(), None);
    let mut stage = stage();

    injector.push(Item { id: 1, name: "one" });

    // The matcher says when it has news, and again once a match it was not waited for is done.
    while picker.selected_item().is_none() {
        sent.timers.fire();
        sent.refreshes.recv_timeout(Duration::from_secs(10)).expect("the matcher has news");
        stage.handle(|ctx| picker.on_refresh(&WINDOW, ctx)).expect("refreshes");
    }
    assert_eq!(picker.selected_item().map(|item| item.id), Some(1));
}

#[test]
fn an_item_pushed_to_a_list_matcher_is_listed_once_the_picker_hears_of_it() {
    let (mut picker, injector, sent) = shown::<NoOpMatcher<Item>>(config(), None);
    let mut stage = stage();

    injector.push(Item { id: 1, name: "one" });
    assert!(picker.selected_item().is_none(), "a snapshot lists what the last refresh took in");

    sent.refreshes.recv_timeout(Duration::from_secs(10)).expect("the matcher says it has news");
    stage.handle(|ctx| picker.on_refresh(&WINDOW, ctx)).expect("refreshes");
    assert_eq!(picker.selected_item().map(|item| item.id), Some(1));
}

#[test]
fn what_an_old_injector_pushes_after_a_restart_is_not_listed() {
    lists_only_what_was_pushed_since_the_restart::<NoOpMatcher<Item>>();
    lists_only_what_was_pushed_since_the_restart::<NucleoMatcher<Item>>();
}

/// The cut-off every [`PickerMatcher::restart`] promises.
fn lists_only_what_was_pushed_since_the_restart<M: PickerMatcher<Item>>() {
    let mut matcher = M::new(Arc::new(|| {}));
    let old = matcher.injector();

    let new = matcher.restart();
    old.push(Item { id: 1, name: "stale" });
    new.push(Item { id: 2, name: "fresh" });
    while matcher.tick(10) {}

    assert_eq!(matcher.snapshot().matched_item_count(), 1);
    assert_eq!(matcher.snapshot().get_item(0).map(|item| item.id), Some(2));
}

/// A picker that lists what its owner pushes for each query.
type Asking = PickerWidget<NoOpMatcher<Item>, Item>;

struct AskingMode;

register_mode! {
    AskingMode {
        const ID: &'static str = "keydo_picker.tests.asking";
        const TITLE: &'static str = "Asking";
        const DESCRIPTION: &'static str = "A picker under test that asks for each query";
        type Widget = Asking;
    }
}

/// The queries a picker has handed over, oldest first.
type HandedOver = Arc<Mutex<Vec<String>>>;

/// A picker that hands its query over once it has stood for the debounce, and the queries it
/// has handed over.
fn debounced(dispatch: DispatchBus) -> (Asking, PickerInjector<Item>, HandedOver) {
    let handed_over = HandedOver::default();
    let queries = Arc::clone(&handed_over);
    let on_query_change: QueryChangeCallback<Item> = Arc::new(move |query, _| {
        queries.lock().expect("queries").push(query.to_string());
    });
    let config =
        PickerConfig { debounce_ms: 60_000, recreate_injector_on_query_change: true, ..config() };
    let (picker, injector) = PickerWidget::new(config, None, Some(on_query_change), dispatch);
    (picker, injector, handed_over)
}

/// Floats a [`debounced`] picker in the stage's window, focused, on the stage's bus.
fn ask_in(stage: &mut Stage) -> HandedOver {
    let (picker, _, handed_over) = debounced(stage.dispatch().clone());
    stage.handle(|ctx| {
        let mut window = ctx.current_window().expect("a window");
        picker.open_floating::<AskingMode>(&mut window, 10).expect("the picker opens");
    });
    handed_over
}

/// Types `query` into the focused picker, as an edit of its input does.
fn type_query(stage: &mut Stage, query: &str) {
    stage.act(|picker: &mut Asking, _, _| {
        picker.input.set_text(query);
        picker.query_edited();
    });
}

fn handed_over(queries: &HandedOver) -> Vec<String> {
    queries.lock().expect("queries").clone()
}

#[test]
fn a_query_is_not_handed_over_before_it_has_stood_for_the_debounce() {
    let mut stage = stage();
    let queries = ask_in(&mut stage);

    type_query(&mut stage, "a");
    let window = stage.window().id;
    stage.tell::<PickerRefresh>(window);

    assert!(handed_over(&queries).is_empty());
}

#[test]
fn what_a_query_listed_goes_as_soon_as_the_query_is_edited() {
    let (dispatch, sent) = sending();
    let (mut picker, injector, _) = debounced(dispatch);
    picker.refresh.shown_in(WINDOW);
    sent.refreshes.try_recv().expect("showing it refreshes it");
    let mut stage = stage();
    injector.push(Item { id: 1, name: "one" });
    stage.handle(|ctx| picker.on_refresh(&WINDOW, ctx)).expect("refreshes");
    assert!(picker.selected_item().is_some());

    picker.input.set_text("a");
    picker.query_edited();

    assert!(picker.selected_item().is_none(), "nothing listed for the old query can be picked");
}

#[test]
fn a_query_that_has_stood_for_the_debounce_is_handed_over_once() {
    let mut stage = stage();
    let queries = ask_in(&mut stage);
    type_query(&mut stage, "a");

    assert_eq!(stage.fire_timers(), 1);
    assert_eq!(stage.fire_timers(), 0);

    assert_eq!(handed_over(&queries), ["a"]);
}

#[test]
fn typing_within_the_debounce_waits_for_the_query_typed_last() {
    let mut stage = stage();
    let queries = ask_in(&mut stage);
    type_query(&mut stage, "a");

    type_query(&mut stage, "ab");
    stage.fire_timers();

    assert_eq!(handed_over(&queries), ["ab"], "the query typed over is not");
}

#[test]
fn each_picker_in_a_window_hands_over_only_its_own_query() {
    let mut stage = stage();
    let first = ask_in(&mut stage);
    type_query(&mut stage, "a");
    let second = ask_in(&mut stage);
    type_query(&mut stage, "b");

    assert_eq!(stage.fire_timers(), 2);

    assert_eq!(handed_over(&first), ["a"]);
    assert_eq!(handed_over(&second), ["b"]);
}

#[test]
fn a_closed_picker_hands_over_no_query() {
    let mut stage = stage();
    let queries = ask_in(&mut stage);
    type_query(&mut stage, "a");

    stage.act(|picker: &mut Asking, _, _| picker.close());
    stage.fire_timers();

    assert!(handed_over(&queries).is_empty());
}

#[test]
fn a_closed_picker_asks_for_nothing() {
    let (picker, injector, sent) = shown::<NoOpMatcher<Item>>(config(), None);

    picker.close();
    injector.push(Item { id: 1, name: "one" });

    assert!(sent.refreshes.try_recv().is_err());
}

#[test]
fn a_picker_that_is_gone_asks_for_nothing() {
    let (picker, _, sent) = shown::<NoOpMatcher<Item>>(config(), None);
    let refresh = picker.refresh.clone();

    drop(picker);
    refresh.refresh();

    assert!(sent.refreshes.try_recv().is_err());
}

/// Where a preview was last drawn, and where it was last settled.
#[derive(Clone, Default)]
struct Where {
    drawn: Arc<Mutex<Option<Rect>>>,
    settled: Arc<Mutex<Option<Rect>>>,
}

impl PreviewWidget<Item> for Where {
    fn update_selected_item(&mut self, _item: Option<Item>, _query: &str) {}

    fn render(&self, area: Rect, _: &mut Cells, _: &ViewContext) {
        *self.drawn.lock().expect("drawn") = Some(area);
    }

    fn settle(&mut self, area: Option<Rect>, _: &mut dyn ExecutionContext) {
        *self.settled.lock().expect("settled") = area;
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
fn a_preview_settles_where_the_picker_draws_it() {
    let preview = Where::default();
    let (picker, mut stage) = previewing(&preview);

    stage.handle(|ctx| {
        let mut window = ctx.current_window().expect("a window");
        picker.open::<Picking>(&mut window).expect("the picker opens");
    });
    let settled = *preview.settled.lock().expect("settled");
    assert!(stage.tell::<PickerRefresh>(WINDOW), "the picker takes it");
    stage.draw();

    assert!(settled.is_some(), "it settles before any frame is drawn");
    assert_eq!(settled, *preview.drawn.lock().expect("drawn"));
}

#[test]
fn the_preview_of_a_floating_picker_settles_where_the_picker_draws_it() {
    let preview = Where::default();
    let (mut picker, mut stage) = previewing(&preview);
    picker.set_placement(Box::new(|_, _| Rect::new(4, 2, 40, 12)));

    stage.handle(|ctx| {
        let mut window = ctx.current_window().expect("a window");
        picker.open_floating::<Picking>(&mut window, 10).expect("the picker opens");
    });
    let settled = *preview.settled.lock().expect("settled");
    stage.draw();

    assert!(settled.is_some(), "it settles before any frame is drawn");
    assert_eq!(settled, *preview.drawn.lock().expect("drawn"));
}
