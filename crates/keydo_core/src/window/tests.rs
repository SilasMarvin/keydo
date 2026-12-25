use std::any::Any;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use crossterm::event::Event as CrosstermEvent;
use crossterm::event::KeyEvent;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::*;
use crate::action::WidgetActionOutcome;
use crate::command::CommandExt;
use crate::config::EditorConfig;
use crate::config::GlobalConfig;
use crate::config::ThemeConfig;
use crate::context::Call;
use crate::context::Ctx;
use crate::context::CtxMut;
use crate::context::Of;
use crate::context::Taken;
use crate::context::WindowLookup;
use crate::dispatch::DispatchBus;
use crate::keymap::LayerId;
use crate::live_config::LiveConfig;
use crate::multiplexer::LaunchMode;
use crate::register_mode;
use crate::runtime::GlobalRuntime;
use crate::term::KeyModifiers;
use crate::term::MouseButton;
use crate::term::MouseEvent;
use crate::term::TerminalEvent;
use crate::test::engine::NoopDispatchSink;
use crate::test::engine::RecordingMultiplexer;
use crate::test::engine::env_with_multiplexer;
use crate::theme::NOCTIS_BORDO;
use crate::tui::widget::Floatable;
use crate::tui::widget::FloatingFocusEntry;
use crate::tui::widget::FloatingRenderOnlyEntry;
use crate::tui::widget::Focus;
use crate::tui::widget::Focusable;
use crate::tui::widget::RenderOnly;
use crate::tui::widget::RenderOnlyEntry;
use crate::tui::widget::Renderable;
use crate::tui::widget::cursor::Cursor;
use crate::tui::widget::editor::NoopEditorMovementFactory;
use crate::window::handle::Handle;
use crate::window::listener::EventListenerError;

const OTHER_WIDGET_MODE_ID: &str = "test.window.other.mode";
const OTHER_WIDGET_ALT_MODE_ID: &str = "test.window.other.mode.alt";

#[derive(Default)]
struct OtherWidget;

impl Renderable for OtherWidget {
    type Mount = Focus;

    fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
}

impl Focusable for OtherWidget {}

struct OtherWidgetMode;
impl crate::mode::Mode for OtherWidgetMode {
    const ID: &'static str = OTHER_WIDGET_MODE_ID;
    const TITLE: &'static str = "Other";
    const DESCRIPTION: &'static str = "Mode tied to a different widget type.";
    type Widget = OtherWidget;
}

register_mode!(OtherWidgetMode);

struct OtherWidgetAltMode;
impl crate::mode::Mode for OtherWidgetAltMode {
    const ID: &'static str = OTHER_WIDGET_ALT_MODE_ID;
    const TITLE: &'static str = "Other";
    const DESCRIPTION: &'static str = "Mode tied to a different widget type.";
    type Widget = OtherWidget;
}

register_mode!(OtherWidgetAltMode);

#[derive(Default)]
struct Widget2;

impl Renderable for Widget2 {
    type Mount = Focus;

    fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
}

impl Focusable for Widget2 {}

impl Floatable for Widget2 {
    fn place(&self, _ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        Some(Rect::new(0, 0, 4, 1))
    }
}

const WIDGET2_MODE: &str = "test.widget2.mode";

struct Widget2Mode;
impl crate::mode::Mode for Widget2Mode {
    const ID: &'static str = WIDGET2_MODE;
    const TITLE: &'static str = "Other";
    const DESCRIPTION: &'static str = "Filler.";
    type Widget = Widget2;
}

register_mode!(Widget2Mode);

/// Stands in for the engine, which is what applies a handler's queued writes.
fn apply_own(window: &mut Window, ops: Vec<(WindowId, WindowOp)>, env: &EngineEnv) {
    assert!(ops.iter().all(|(id, _)| *id == window.id), "every op is for this window");
    let own = ops.into_iter().map(|(_, op)| op).collect();
    window.apply_window_ops(own, env).expect("ops applied");
}

/// No other windows in a unit test.
struct NoWindows;

impl WindowLookup for NoWindows {
    fn window(&self, _window_id: WindowId) -> Option<&Window> {
        None
    }
}

/// Runs `run` with the contexts a handler in a lone window is made from.
fn with_factory<R>(run: impl FnOnce(&CtxFactory<'_>) -> R) -> R {
    let dispatch = DispatchBus::new(Arc::new(NoopDispatchSink));
    run(&CtxFactory::new(test_env(), &dispatch, &NoWindows))
}

/// What a part in `window` reads.
fn read<R>(window: &Window, read: impl FnOnce(Ctx<'_, InWindow>) -> R) -> R {
    with_factory(|factory| factory.read(window, read))
}

fn area_of(window: &Window, id: WidgetId) -> Option<Rect> {
    read(window, |ctx| ctx.area_of(id))
}

fn make_window() -> Window {
    Window::new(
        100,
        40,
        FocusEntry::new::<OtherWidgetMode>(OtherWidget),
        Arc::new(NoopDispatchSink),
        None,
        None,
        ClientEnv::default(),
        test_env(),
    )
}

#[derive(Default)]
struct Counter {
    hits: u32,
    settles: u32,
}

impl Renderable for Counter {
    type Mount = RenderOnly;

    fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}

    fn settle(&mut self, _ctx: &mut CtxMut<'_, Of<Self>>) {
        self.settles += 1;
    }
}

fn settle_once(window: &mut Window) {
    let _ = settle_collecting(window);
}

/// Settle every widget and hand back what the settles queued.
fn settle_collecting(window: &mut Window) -> Vec<(WindowId, WindowOp)> {
    with_factory(|factory| window.settle_widgets(factory))
}

/// Queues its own removal the first time it settles, and not again.
struct SelfCloser {
    asked: bool,
}

impl Renderable for SelfCloser {
    type Mount = RenderOnly;

    fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}

    fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
        if !self.asked {
            ctx.remove();
            self.asked = true;
        }
    }
}

fn dock_self_closer(window: &mut Window, id: WidgetId, priority: u8) {
    window.add_docked_widget_with_id(
        id,
        DockedEntry::RenderOnly(RenderOnlyEntry::new(SelfCloser { asked: false })),
        DockPosition::Bottom,
        1,
        priority,
    );
}

#[test]
fn a_settle_can_write_to_its_window() {
    let mut window = make_window();
    let (first, second): (WidgetId, WidgetId) =
        (WidgetId::from_raw(4244), WidgetId::from_raw(4246));
    dock_self_closer(&mut window, first, 50);
    dock_self_closer(&mut window, second, 51);

    let ops = settle_collecting(&mut window);

    // Two of them, so collecting only the last widget's writes would not be enough.
    let removed: Vec<WidgetId> = ops
        .iter()
        .filter_map(|(_, op)| match op {
            WindowOp::RemoveWidget { widget_id } => Some(*widget_id),
            _ => None,
        })
        .collect();
    assert_eq!(removed.len(), 2, "every settle's writes come back, not just the last");
    assert!(removed.contains(&first) && removed.contains(&second));
}

#[test]
fn settle_reaches_render_only_widgets_every_pass() {
    let mut window = make_window();
    let docked_id = WidgetId::from_raw(4243);
    window.add_docked_widget_with_id(
        docked_id,
        DockedEntry::RenderOnly(RenderOnlyEntry::new(Counter::default())),
        DockPosition::Bottom,
        1,
        50,
    );

    settle_once(&mut window);
    settle_once(&mut window);

    assert_eq!(
        window.widget_any_mut(docked_id).unwrap().downcast_ref::<Counter>().unwrap().settles,
        2,
        "render-only widgets settle too, on every pass"
    );
}

fn window_with_editor_main(text: &str) -> Window {
    let buffer = crate::buffer::core::Buffer::from_rope_with_source(
        crate::buffer::core::BufferSource::Memory { name: "settle-test".into() },
        ropey::Rope::from_str(text),
        None,
    );
    let editor = Editor::new(
        SharedBuffer::new(buffer),
        crate::tui::widget::editor::movement::EditorMovementFactory::create(
            &NoopEditorMovementFactory,
        ),
        WindowId::new(1),
    );
    Window::new(
        100,
        40,
        FocusEntry::in_mode(editor, ModeId::new(OTHER_WIDGET_MODE_ID)),
        Arc::new(NoopDispatchSink),
        None,
        None,
        ClientEnv::default(),
        test_env(),
    )
}

#[test]
fn settling_a_window_reaches_a_document_owned_by_a_widget() {
    // The document is not in the store -- the editor holds it -- so it only
    // settles because the editor forwards.
    let mut window = window_with_editor_main("abc");
    let main_id = window.main_widget_id();

    window
        .widget_any_mut(main_id)
        .unwrap()
        .downcast_mut::<Editor>()
        .unwrap()
        .document
        .set_selection(Selection::single(10, 12));

    settle_once(&mut window);

    let selection = window
        .widget_any_mut(main_id)
        .unwrap()
        .downcast_ref::<Editor>()
        .unwrap()
        .document
        .selection()
        .clone();
    assert_eq!(
        (selection.primary().anchor, selection.primary().head),
        (3, 3),
        "a selection past the end of the rope is clamped by settling"
    );
}

#[test]
fn widget_any_mut_resolves_docked_and_main_and_misses_gone() {
    let mut window = make_window();

    // A docked render widget is resolvable and downcasts to its concrete type.
    let docked_id = WidgetId::from_raw(4242);
    window.add_docked_widget_with_id(
        docked_id,
        DockedEntry::RenderOnly(RenderOnlyEntry::new(Counter::default())),
        DockPosition::Bottom,
        1,
        50,
    );
    if let Some(any) = window.widget_any_mut(docked_id) {
        any.downcast_mut::<Counter>().expect("docked widget resolves").hits += 1;
    }
    assert_eq!(
        window.widget_any_mut(docked_id).unwrap().downcast_ref::<Counter>().unwrap().hits,
        1,
        "mutation through widget_any_mut persists"
    );

    // The main widget is resolvable by its id.
    let main_id = window.main_widget_id();
    assert!(window.widget_any_mut(main_id).is_some(), "main widget resolves");

    // A widget that was never added (or was removed) resolves to None.
    assert!(
        window.widget_any_mut(WidgetId::from_raw(9999)).is_none(),
        "unknown id is a no-op target"
    );
}

/// Runs `f` with the widget `id` out of its slot, reading the window as its own handler does.
fn lifted<R>(
    window: &mut Window,
    id: WidgetId,
    f: impl FnOnce(Ctx<'_, InWindow>) -> R,
) -> Option<R> {
    let env = test_env();
    let dispatch = DispatchBus::new(Arc::new(NoopDispatchSink));
    let call = Call::new(env, &dispatch, &NoWindows);
    let rt = Rt { call: &call };
    window.with_detached(rt, id, |_, window| f(Ctx::at(rt, WindowAt::outside_a_pass(window), ())))
}

/// A second `OtherWidget`, docked and focusable, so scans have more than one
/// candidate of the same type.
fn dock_other_widget(window: &mut Window, id: WidgetId) {
    window.add_docked_widget_with_id(
        id,
        DockedEntry::Focus(FocusEntry::new::<OtherWidgetMode>(OtherWidget)),
        DockPosition::Bottom,
        1,
        50,
    );
}

#[test]
fn a_window_knows_where_its_widgets_go_while_one_of_them_is_out_of_its_slot() {
    let mut window = make_window();
    let (main, docked) = (window.main_widget_id(), WidgetId::from_raw(4242));
    dock_other_widget(&mut window, docked);
    let full = window.full();
    let below = Rect { y: full.height - 1, height: 1, ..full };
    let above = Rect { height: full.height - 1, ..full };
    assert_eq!((area_of(&window, main), area_of(&window, docked)), (Some(above), Some(below)));

    for out in [main, docked] {
        let seen = lifted(&mut window, out, |ctx| {
            (ctx.area_of(out), ctx.area_of(main), ctx.area_of(docked))
        });
        let expected = if out == main { above } else { below };
        assert_eq!(seen, Some((Some(expected), Some(above), Some(below))));
    }
}

#[test]
fn iter_scans_find_widgets_and_exclude_the_detached_one() {
    let mut window = make_window(); // main widget is an `OtherWidget`
    let docked_id = WidgetId::from_raw(7777);
    dock_other_widget(&mut window, docked_id);
    let count = |window: &Window| read(window, |ctx| ctx.read_all::<OtherWidget>().count());

    // Both focusable `OtherWidget`s are visible; a `Widget2` is not present.
    assert_eq!(count(&window), 2, "sees main + docked");
    assert_eq!(read(&window, |ctx| ctx.read_all::<Widget2>().count()), 0, "absent type");

    // While a widget is detached it must be invisible to the scans.
    lifted(&mut window, docked_id, |ctx| {
        assert_eq!(ctx.read_all::<OtherWidget>().count(), 1, "detached one is excluded");
    })
    .expect("docked widget detaches");
    assert_eq!(count(&window), 2, "restore re-exposes it");

    // Detaching the main widget excludes it too.
    let main_id = window.main_widget_id();
    lifted(&mut window, main_id, |ctx| {
        assert_eq!(ctx.read_all::<OtherWidget>().count(), 1, "main excluded");
    })
    .expect("main widget detaches");
    assert_eq!(count(&window), 2, "main restored");
}

#[test]
fn scan_yields_handles_that_address_the_right_widget() {
    let mut window = make_window();
    let docked_id = WidgetId::from_raw(7778);
    dock_other_widget(&mut window, docked_id);

    let handles: Vec<Handle<OtherWidget>> =
        read(&window, |ctx| ctx.read_all::<OtherWidget>().map(|(h, _)| h).collect());
    assert_eq!(handles.len(), 2);
    assert_ne!(handles[0], handles[1], "two mounts, two distinct handles");

    let mut ids: Vec<WidgetId> = handles.iter().map(|h| h.id()).collect();
    ids.sort_unstable();
    let mut expected = vec![window.main_widget_id(), docked_id];
    expected.sort_unstable();
    assert_eq!(ids, expected, "one handle for each widget");

    for handle in &handles {
        assert!(read(&window, |ctx| ctx.read(*handle).is_some()), "handle resolves back");
    }

    // A removed widget's handle stops resolving.
    let docked_handle = Handle::<OtherWidget>::new(docked_id);
    window.remove_widget(docked_id);
    assert!(read(&window, |ctx| ctx.read(docked_handle).is_none()), "removed handle is dead");
}

#[test]
fn read_main_answers_only_for_the_main_widget() {
    let mut window = make_window(); // main is an `OtherWidget`
    let main_is = |window: &Window| read(window, |ctx| ctx.read_main::<OtherWidget>().is_some());
    assert!(main_is(&window), "main is an OtherWidget");
    assert!(
        read(&window, |ctx| ctx.read_main::<Widget2>().is_none()),
        "wrong type is an ordinary None"
    );

    // A docked `OtherWidget` must not be mistaken for the main one.
    dock_other_widget(&mut window, WidgetId::from_raw(7779));
    assert_eq!(read(&window, |ctx| ctx.read_all::<OtherWidget>().count()), 2);
    assert!(main_is(&window), "still resolves to main, not the dock");
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "read itself")]
fn a_widget_reading_itself_while_out_of_its_slot_is_caught() {
    let mut window = make_window();
    let docked_id = WidgetId::from_raw(7780);
    dock_other_widget(&mut window, docked_id);
    let docked = Handle::<OtherWidget>::new(docked_id);
    lifted(&mut window, docked_id, |ctx| ctx.read(docked).is_some());
}

/// A floating widget placed against the main widget, wherever that is.
struct BesideMain;

impl Renderable for BesideMain {
    type Mount = RenderOnly;

    fn render(&self, _: Rect, _: &mut Buffer, _: Ctx<'_, Of<Self>>) {}
}

impl Floatable for BesideMain {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        ctx.read_main::<OtherWidget>().map(|_| Rect::new(0, 0, 4, 1))
    }
}

#[test]
fn a_float_placed_while_the_main_widget_is_out_reads_it_as_absent() {
    let mut window = make_window();
    let float = WidgetId::from_raw(7781);
    let entry = FloatingEntry::RenderOnly(FloatingRenderOnlyEntry::new(BesideMain));
    window.add_floating_widget_with_id(float, entry, 1);
    let main = window.main_widget_id();

    let placed = lifted(&mut window, main, |ctx| ctx.area_of(float));

    assert_eq!(placed, Some(None), "it hides rather than tripping the self-read check");
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "read itself")]
fn the_main_widget_reading_itself_while_out_of_its_slot_is_caught() {
    let mut window = make_window();
    let main = window.main_widget_id();
    lifted(&mut window, main, |ctx| ctx.read_main::<OtherWidget>().is_some());
}

#[test]
fn scalar_reads_survive_the_detached_widget() {
    // The detach record is what lets the identity reads stay answerable while
    // a slot is empty. Without it these paths hit the `None` and panic.
    let mut window = make_window(); // focus starts on the main widget
    let expected = window.focused_widget();
    let main_id = window.main_widget_id();

    lifted(&mut window, main_id, |ctx| {
        assert_eq!(ctx.focused_widget(), expected, "focus resolves via the detach record");
        assert_eq!(ctx.main_widget(), expected, "so does the main widget");
        assert_eq!(ctx.window().get_active_mode(), expected.mode(), "and the active mode");
    })
    .expect("main widget detaches");

    assert_eq!(window.focused_widget(), expected, "unchanged once restored");
    assert_eq!(window.main_widget_info(), expected);
}

#[test]
fn focus_stack_most_recent_does_not_skip_the_detached_widget() {
    // A focus stack with more than one entry: if the detached widget were
    // invisible to the scan, this would silently return the *other* entry
    // instead of erroring — the failure this guards is a wrong answer, not a
    // missing one.
    let mut window = make_window();
    let docked_id = WidgetId::from_raw(4343);
    dock_other_widget(&mut window, docked_id);
    let docked_focus = FocusId::new(docked_id);
    window.set_focus_existing(docked_focus).expect("docked widget is focusable");

    let expected = window.focus_stack_most_recent();
    assert_eq!(expected.id, docked_focus, "the docked widget is most recent");

    lifted(&mut window, docked_id, |ctx| {
        let most_recent = ctx.window().focus_stack_most_recent();
        assert_eq!(most_recent, expected, "detached entry still answers");
    })
    .expect("docked widget detaches");
    assert_eq!(window.focus_stack_most_recent(), expected, "unchanged once restored");
}

#[test]
fn detaching_a_render_only_widget_still_records_the_detach() {
    // A render-only widget has no focus identity, so the record carries only
    // its id — which is what keeps `detached` populated for the decorator
    // widgets (status line, gutters) this mechanism exists to serve.
    let mut window = make_window();
    let render_id = WidgetId::from_raw(4444);
    window.add_docked_widget_with_id(
        render_id,
        DockedEntry::RenderOnly(RenderOnlyEntry::new(Counter::default())),
        DockPosition::Bottom,
        1,
        50,
    );

    let expected_focus = window.focused_widget();
    lifted(&mut window, render_id, |ctx| {
        let w = ctx.window();
        let detached = w.detached.as_ref().expect("a render-only detach is recorded");
        assert_eq!(detached.widget_id, render_id);
        assert!(detached.active.is_none(), "render-only widgets have no focus identity");
        assert_eq!(w.focused_widget(), expected_focus, "focus is unaffected");
    })
    .expect("render-only widget detaches");
    assert!(window.detached.is_none(), "record cleared on restore");
}

#[test]
fn detaching_an_unfocused_widget_leaves_focus_alone() {
    let mut window = make_window(); // focus is on main
    let expected = window.focused_widget();

    let docked_id = WidgetId::from_raw(4242);
    dock_other_widget(&mut window, docked_id);

    // The detach record names the docked widget, not the focused one, so the
    // focus read must fall through to the live lookup.
    lifted(&mut window, docked_id, |ctx| {
        assert_eq!(ctx.focused_widget(), expected, "still reports the focused main widget");
    })
    .expect("docked widget detaches");
    assert_eq!(window.focused_widget(), expected);
}

/// Mounts a `Widget2` attached to whatever `window` has focused, while it stays focused.
fn mount_floating(window: &mut Window) -> FocusId {
    let floating = FocusId::new(WidgetId::fresh());
    let host = window.focused_widget();
    let attached =
        Attached::floating(host.id, host.mode, Lifetime::WhileFocusedInMode, floating.widget_id());
    let entry = FloatingFocusEntry::new::<Widget2Mode>(Widget2);
    assert!(window.attach_floating(attached, entry.into(), 10), "the host is focused in its mode");
    floating
}

type Told = Arc<parking_lot::Mutex<Option<TypeId>>>;

/// Keeps the type of `host` as `ctx` reads it while the float is placed.
fn probe(host: Option<WidgetId>, told: &Told, ctx: Ctx<'_, InWindow>) {
    let host = host.and_then(|id| ctx.window().widget_any(id));
    *told.lock() = host.map(|widget| widget.type_id());
}

/// A floating widget that keeps the type of the widget it floats over, read as it is placed.
struct HostProbe {
    host: Option<WidgetId>,
    told: Told,
}

impl Renderable for HostProbe {
    type Mount = RenderOnly;

    fn render(&self, _: Rect, _: &mut Buffer, _: Ctx<'_, Of<Self>>) {}
}

impl Floatable for HostProbe {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        probe(self.host, &self.told, ctx.in_window());
        Some(Rect::new(0, 0, 4, 1))
    }
}

/// [`HostProbe`], taking keys.
struct FocusProbe {
    host: Option<WidgetId>,
    told: Told,
}

impl Renderable for FocusProbe {
    type Mount = Focus;

    fn render(&self, _: Rect, _: &mut Buffer, _: Ctx<'_, Of<Self>>) {}
}

impl Focusable for FocusProbe {}

impl Floatable for FocusProbe {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        probe(self.host, &self.told, ctx.in_window());
        Some(Rect::new(0, 0, 4, 1))
    }
}

struct FocusProbeMode;
impl crate::mode::Mode for FocusProbeMode {
    const ID: &'static str = "test.window.focus_probe.mode";
    const TITLE: &'static str = "Probe";
    const DESCRIPTION: &'static str = "Filler.";
    type Widget = FocusProbe;
}

register_mode!(FocusProbeMode);

/// A main widget that counts how often it is asked where its cursor is.
struct CursorAsked(Arc<AtomicUsize>);

impl Renderable for CursorAsked {
    type Mount = Focus;

    fn render(&self, _: Rect, _: &mut Buffer, _: Ctx<'_, Of<Self>>) {}
}

impl Focusable for CursorAsked {
    fn cursor(&self, _: Rect, _: Ctx<'_, Of<Self>>) -> Option<Cursor> {
        self.0.fetch_add(1, Ordering::SeqCst);
        None
    }
}

/// A floating widget that goes where the cursor beneath it is.
struct AtTheCursor;

impl Renderable for AtTheCursor {
    type Mount = RenderOnly;

    fn render(&self, _: Rect, _: &mut Buffer, _: Ctx<'_, Of<Self>>) {}
}

impl Floatable for AtTheCursor {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        let at = ctx.cursor().unwrap_or_default();
        Some(Rect::new(at.x, at.y, 4, 1))
    }
}

#[test]
fn placing_a_floating_widget_finds_the_cursor_only_if_one_beneath_it_asks() {
    let asked = Arc::new(AtomicUsize::new(0));
    let main = FocusEntry::in_mode(CursorAsked(Arc::clone(&asked)), ModeId::new("test.cursor"));
    let mut window = Window::new(
        100,
        40,
        main,
        Arc::new(NoopDispatchSink),
        None,
        None,
        ClientEnv::default(),
        test_env(),
    );
    let probe = || {
        let probe = HostProbe { host: None, told: Arc::default() };
        FloatingEntry::RenderOnly(FloatingRenderOnlyEntry::new(probe))
    };
    let at_the_cursor = FloatingEntry::RenderOnly(FloatingRenderOnlyEntry::new(AtTheCursor));
    let [below, asks, above] = [5001, 5002, 5003].map(WidgetId::from_raw);
    window.add_floating_widget_with_id(below, probe(), 1);
    window.add_floating_widget_with_id(asks, at_the_cursor, 2);
    window.add_floating_widget_with_id(above, probe(), 3);

    let has_area = lifted(&mut window, below, |ctx| ctx.area_of(below).is_some());
    assert_eq!(has_area, Some(true));
    assert_eq!(asked.load(Ordering::SeqCst), 0, "nothing placed asked for the cursor");

    lifted(&mut window, above, |_| ()).expect("it is in the window");
    assert_eq!(asked.load(Ordering::SeqCst), 1, "the widget beneath asked, once");
}

#[test]
fn a_call_lays_its_window_out_once_however_often_it_asks() {
    let asked = Arc::new(AtomicUsize::new(0));
    let main = FocusEntry::in_mode(CursorAsked(Arc::clone(&asked)), ModeId::new("test.cursor"));
    let mut window = Window::new(
        100,
        40,
        main,
        Arc::new(NoopDispatchSink),
        None,
        None,
        ClientEnv::default(),
        test_env(),
    );
    let at_the_cursor = FloatingEntry::RenderOnly(FloatingRenderOnlyEntry::new(AtTheCursor));
    let float = WidgetId::from_raw(5101);
    window.add_floating_widget_with_id(float, at_the_cursor, 1);

    let answers = with_factory(|factory| {
        factory.read(&window, |ctx| {
            let first: Vec<Placed> = ctx.placed().collect();
            (first, ctx.placed().collect::<Vec<_>>(), ctx.area_of(float), ctx.cursor())
        })
    });

    let (first, second, area, _) = answers;
    assert_eq!(first, second);
    assert!(area.is_some());
    assert_eq!(asked.load(Ordering::SeqCst), 1, "one layout found the cursor once");
}

fn draw(window: &mut Window) {
    let mut buffer = Buffer::empty(window.full());
    with_factory(|factory| {
        factory.draw(window, &mut buffer);
    });
}

#[test]
fn the_window_is_drawn_on_the_theme_background_and_its_floats_on_the_popup_one() {
    let mut window = window_with_editor_main("text\n");
    mount_floating(&mut window);
    let env = crate::test::engine::env(EditorConfig::default());
    let before = GlobalConfig::clone(&env.live_config().load().config);
    let after = GlobalConfig { theme: ThemeConfig::new(NOCTIS_BORDO), ..before };
    let runtime = GlobalRuntime::built_in().expect("runtime");
    let runtime = runtime.with_theme(&after.theme).expect("loads");
    let background = runtime.theme().get(ui::BACKGROUND).bg.expect("noctis_bordo sets one");
    let popup = runtime.theme().get(ui::POPUP).bg.expect("and one for popups");
    let (live_config, _writer) = LiveConfig::new(Arc::new(after), Arc::new(runtime));
    let env = env.with_live_config(live_config);
    let dispatch = DispatchBus::new(Arc::new(NoopDispatchSink));
    let area = window.full();
    let mut buffer = Buffer::empty(area);

    CtxFactory::new(&env, &dispatch, &NoWindows).draw(&mut window, &mut buffer);

    assert_eq!(buffer[(area.width - 1, area.height - 1)].bg, background, "past the text");
    assert_eq!(buffer[(3, 0)].bg, popup, "inside the float");
}

#[test]
fn a_floating_attachment_reads_the_widget_it_is_attached_to_as_it_is_placed() {
    let mut window = window_with_editor_main("text\n");
    let told = Told::default();
    let host = window.focused_widget();
    let floating = FocusId::new(WidgetId::fresh());
    let attached =
        Attached::floating(host.id, host.mode, Lifetime::WhileFocusedInMode, floating.widget_id());
    let probe = FocusProbe { host: Some(host.id()), told: Arc::clone(&told) };
    let entry = FloatingFocusEntry::new::<FocusProbeMode>(probe);
    assert!(window.attach_floating(attached, entry.into(), 10));

    draw(&mut window);

    assert_eq!(*told.lock(), Some(TypeId::of::<Editor>()));
}

/// Attaches a render-only [`HostProbe`] to the focused widget, returning its id.
fn attach_render_only(window: &mut Window, told: &Told) -> WidgetId {
    let host = window.focused_widget();
    let widget_id = WidgetId::fresh();
    let attached = Attached::floating(host.id, host.mode, Lifetime::WhileInMode, widget_id);
    let probe = HostProbe { host: Some(host.id()), told: Arc::clone(told) };
    let entry = FloatingRenderOnlyEntry::new(probe);
    assert!(window.attach_floating(attached, FloatingEntry::RenderOnly(entry), 10));
    widget_id
}

#[test]
fn a_render_only_attachment_reads_its_host_as_it_is_placed() {
    let mut window = window_with_editor_main("text\n");
    let told = Told::default();
    attach_render_only(&mut window, &told);

    draw(&mut window);

    assert_eq!(*told.lock(), Some(TypeId::of::<Editor>()));
}

#[test]
fn a_render_only_attachment_comes_down_when_its_host_leaves_its_mode() {
    let mut window = make_window();
    let widget_id = attach_render_only(&mut window, &Told::default());

    let focus_id = window.main_focus_id();
    apply(&mut window, WindowOp::SetMode { focus_id, mode: ModeId::new(OTHER_WIDGET_ALT_MODE_ID) });

    assert!(!window.floating_widgets.contains_key(&widget_id));
    assert!(window.attachments.is_empty());
}

type ToldArea = Arc<parking_lot::Mutex<Option<Option<Rect>>>>;

/// A render-only widget that keeps where its host is drawn, as it is placed.
struct HostArea {
    host: WidgetId,
    told: ToldArea,
}

impl Renderable for HostArea {
    type Mount = RenderOnly;

    fn render(&self, _: Rect, _: &mut Buffer, _: Ctx<'_, Of<Self>>) {}
}

impl Floatable for HostArea {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        *self.told.lock() = Some(ctx.area_of(self.host));
        Some(Rect::new(0, 0, 1, 1))
    }
}

/// Attaches a render-only [`HostArea`] at `z_index` to the floating widget `host`.
fn attach_to_float(
    window: &mut Window,
    host: FocusId,
    z_index: u8,
    lifetime: Lifetime,
) -> (WidgetId, ToldArea, bool) {
    let told = ToldArea::default();
    let widget_id = WidgetId::fresh();
    let attached = Attached::floating(host, ModeId::new(WIDGET2_MODE), lifetime, widget_id);
    let probe = HostArea { host: host.widget_id(), told: Arc::clone(&told) };
    let entry = FloatingRenderOnlyEntry::new(probe);
    let mounted = window.attach_floating(attached, FloatingEntry::RenderOnly(entry), z_index);
    (widget_id, told, mounted)
}

#[test]
fn a_render_only_attachment_on_a_floating_one_is_placed_above_it_whatever_its_z() {
    let mut window = window_with_editor_main("text\n");
    let floating = mount_floating(&mut window);
    let (_, told, mounted) = attach_to_float(&mut window, floating, 1, Lifetime::UntilDetached);
    assert!(mounted);

    draw(&mut window);

    assert_eq!(*told.lock(), Some(Some(Rect::new(0, 0, 4, 1))), "its host was placed first");
}

#[test]
fn a_render_only_attachment_comes_down_with_the_floating_one_it_is_on() {
    let mut window = window_with_editor_main("text\n");
    let floating = mount_floating(&mut window);
    let (widget_id, _, _) = attach_to_float(&mut window, floating, 11, Lifetime::UntilDetached);

    apply(&mut window, WindowOp::RemoveWidget { widget_id: floating.widget_id() });

    assert!(!window.floating_widgets.contains_key(&widget_id));
    assert!(window.attachments.is_empty());
}

#[test]
fn a_float_attached_to_a_float_goes_just_above_it_past_one_in_between() {
    let mut window = window_with_editor_main("text\n");
    let host = mount_floating(&mut window);
    let between = WidgetId::fresh();
    let entry = FloatingFocusEntry::new::<Widget2Mode>(Widget2);
    window.add_floating_widget_with_id(between, entry.into(), 11);
    let (child, _, _) = attach_to_float(&mut window, host, 12, Lifetime::UntilDetached);

    let order = window.floats_in_order();

    assert_eq!(order, [host.widget_id(), child, between]);
}

#[test]
fn a_float_that_takes_keys_cannot_attach_to_an_attached_float() {
    let mut window = window_with_editor_main("text\n");
    let host = mount_floating(&mut window);
    let widget_id = WidgetId::fresh();
    let attached =
        Attached::floating(host, ModeId::new(WIDGET2_MODE), Lifetime::UntilDetached, widget_id);
    let entry = FloatingFocusEntry::new::<Widget2Mode>(Widget2);

    assert!(!window.attach_floating(attached, entry.into(), 11));
    assert!(!window.floating_widgets.contains_key(&widget_id));
}

#[test]
fn a_host_leaving_its_mode_takes_down_its_float_and_what_is_attached_to_that() {
    let mut window = make_window();
    let host = mount_floating(&mut window);
    let (child, _, _) = attach_to_float(&mut window, host, 11, Lifetime::UntilDetached);

    let focus_id = window.main_focus_id();
    apply(&mut window, WindowOp::SetMode { focus_id, mode: ModeId::new(OTHER_WIDGET_ALT_MODE_ID) });

    assert!(!is_mounted(&window, host));
    assert!(!window.floating_widgets.contains_key(&child));
    assert!(window.attachments.is_empty());
}

#[test]
fn an_attachment_on_a_floating_one_bound_to_its_mode_is_refused() {
    let mut window = window_with_editor_main("text\n");
    let floating = mount_floating(&mut window);

    let (_, _, mounted) = attach_to_float(&mut window, floating, 11, Lifetime::WhileInMode);

    assert!(!mounted, "an attachment on a floating one lives only as long as its host");
}

#[test]
fn an_attachment_on_a_floating_one_that_needs_it_focused_is_refused() {
    let mut window = window_with_editor_main("text\n");
    let floating = mount_floating(&mut window);

    let (widget_id, _, mounted) =
        attach_to_float(&mut window, floating, 11, Lifetime::WhileFocusedInMode);

    assert!(!mounted, "a floating attachment is never focused");
    assert!(!window.floating_widgets.contains_key(&widget_id));
}

/// A count attached to `window`'s main widget for `lifetime`.
struct Tally(u32);

impl Attachment for Tally {
    const TITLE: &'static str = "Tally";
    type Widget = OtherWidget;
}

fn attach_tally(window: &mut Window, lifetime: Lifetime) -> AttachmentId {
    let host = window.main_widget_info();
    let id = AttachmentId::next();
    assert!(window.attach(Attached::state(id, host.id, host.mode, lifetime, Tally(0))));
    id
}

fn live_floating_ids(window: &Window) -> Vec<WidgetId> {
    window.live_attachments().filter_map(Attached::floating_widget).collect()
}

fn live_ids(window: &Window) -> Vec<AttachmentId> {
    window.live_attachments().map(|attached| attached.id).collect()
}

fn is_attached(window: &Window, id: AttachmentId) -> bool {
    window.attachments.iter().any(|attached| attached.id == id)
}

fn apply(window: &mut Window, op: WindowOp) {
    window.apply_window_ops(vec![op], test_env()).expect("op applies");
}

fn click_at(column: u16, row: u16) -> TerminalInput {
    TerminalInput::Mouse(MouseEvent::new(
        MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        KeyModifiers::empty(),
    ))
}

fn is_mounted(window: &Window, floating: FocusId) -> bool {
    window.floating_widgets.contains_key(&floating.widget_id())
}

#[test]
fn a_floating_attachment_leaves_focus_where_it_was_and_its_keys_are_live_over_it() {
    let mut window = make_window();
    let main = window.focused_widget();

    let floating = mount_floating(&mut window);

    assert_eq!(window.focused_widget(), main, "focus stays on the widget underneath");
    assert_eq!(live_floating_ids(&window), vec![floating.widget_id()]);
    let mode = window.active_widget(floating).mode;
    assert_eq!(mode, ModeId::new(WIDGET2_MODE), "in the floating widget's own mode");
}

#[test]
fn a_mode_pushed_over_its_host_quiets_a_floating_attachment_until_popped() {
    let mut window = make_window();
    let floating = mount_floating(&mut window);
    let focus_id = window.main_focus_id();

    apply(
        &mut window,
        WindowOp::PushMode { focus_id, mode: ModeId::new(OTHER_WIDGET_ALT_MODE_ID) },
    );
    assert!(is_mounted(&window, floating));
    assert!(live_floating_ids(&window).is_empty());

    apply(&mut window, WindowOp::PopMode { focus_id });
    assert_eq!(live_floating_ids(&window), vec![floating.widget_id()]);
}

#[test]
fn a_floating_attachment_closes_when_its_host_leaves_its_mode() {
    let mut window = make_window();
    let floating = mount_floating(&mut window);

    let focus_id = window.main_focus_id();
    apply(&mut window, WindowOp::SetMode { focus_id, mode: ModeId::new(OTHER_WIDGET_ALT_MODE_ID) });

    assert!(!is_mounted(&window, floating));
    assert!(!window.is_attached_widget(floating));
}

#[test]
fn a_floating_attachment_is_quiet_the_moment_its_host_loses_focus() {
    let mut window = make_window();
    let docked = WidgetId::from_raw(4545);
    dock_other_widget(&mut window, docked);
    mount_floating(&mut window);

    // Straight to the focus stack, past the op path that prunes.
    window.set_focus_existing(FocusId::new(docked)).expect("docked widget is focusable");

    assert!(live_floating_ids(&window).is_empty());
}

#[test]
fn a_floating_attachment_closes_when_another_widget_takes_focus() {
    let mut window = make_window();
    let docked = WidgetId::from_raw(4545);
    dock_other_widget(&mut window, docked);
    let floating = mount_floating(&mut window);

    apply(&mut window, WindowOp::SetFocus { focus_id: FocusId::new(docked) });

    assert!(!is_mounted(&window, floating), "a picker over the editor closes its list");
}

#[test]
fn a_floating_attachment_for_a_host_that_has_moved_on_is_not_mounted() {
    let mut window = make_window();
    let host = window.focused_widget();
    window.push_mode_for(host.id, ModeId::new(OTHER_WIDGET_ALT_MODE_ID)).unwrap();

    let floating = FocusId::new(WidgetId::fresh());
    let attached =
        Attached::floating(host.id, host.mode, Lifetime::WhileFocusedInMode, floating.widget_id());
    let entry = FloatingFocusEntry::new::<Widget2Mode>(Widget2);
    let mounted = window.attach_floating(attached, entry.into(), 10);

    assert!(!mounted);
    assert!(!is_mounted(&window, floating));
    assert!(!window.is_attached_widget(floating));
}

#[test]
fn a_floating_attachment_cannot_take_focus() {
    let mut window = make_window();
    let main = window.focused_widget();
    let floating = mount_floating(&mut window);

    let focused = window.set_focus_existing(floating);

    assert!(matches!(focused, Err(WindowError::AttachedFocus { .. })), "got {focused:?}");
    assert_eq!(window.focused_widget(), main);
}

#[test]
fn nothing_attaches_to_a_floating_attachment() {
    let mut window = make_window();
    let floating = mount_floating(&mut window);

    let attached = Attached::state(
        AttachmentId::next(),
        floating,
        ModeId::new(WIDGET2_MODE),
        Lifetime::UntilDetached,
        Tally(0),
    );

    assert!(!window.attach(attached), "it never takes focus, so its keys would never fire");
    assert_eq!(window.detached_states.len(), 1, "a refused state still gets its `detached`");
}

#[test]
fn a_click_on_a_floating_attachment_reaches_it_without_focusing_it() {
    let mut window = make_window();
    let main = window.focused_widget();
    let floating = mount_floating(&mut window);
    let area = Rect::new(0, 0, 4, 1);
    window.on_screen.placed.push(Placed { id: floating.widget_id(), area, floating: true });

    assert_eq!(window.input_target(&click_at(1, 0)), Some(floating));
    assert_eq!(window.focused_widget(), main);
}

#[test]
fn a_click_that_moves_focus_closes_the_floating_attachment() {
    let mut window = make_window();
    let docked = WidgetId::from_raw(4545);
    dock_other_widget(&mut window, docked);
    let floating = mount_floating(&mut window);
    let area = Rect::new(0, 10, 10, 1);
    window.on_screen.placed.push(Placed { id: docked, area, floating: false });

    window.input_target(&click_at(1, 10));

    assert!(!is_mounted(&window, floating));
}

#[test]
fn a_removed_floating_attachment_takes_its_keys_with_it() {
    let mut window = make_window();
    let floating = mount_floating(&mut window);

    assert!(window.remove_widget(floating.widget_id()));

    assert!(live_floating_ids(&window).is_empty());
    assert!(!window.is_attached_widget(floating));
}

#[test]
fn a_floating_attachment_closes_with_its_host() {
    let mut window = make_window();
    let docked = WidgetId::from_raw(4545);
    dock_other_widget(&mut window, docked);
    window.set_focus_existing(FocusId::new(docked)).expect("docked widget is focusable");
    let floating = mount_floating(&mut window);

    apply(&mut window, WindowOp::RemoveWidget { widget_id: docked });

    assert!(!is_mounted(&window, floating));
}

#[test]
fn a_floating_attachment_closes_when_its_host_is_replaced() {
    let mut window = make_window();
    let floating = mount_floating(&mut window);

    let focus_id = FocusId::new(WidgetId::fresh());
    let widget = FocusEntry::new::<OtherWidgetMode>(OtherWidget);
    apply(&mut window, WindowOp::SetMain { focus_id, widget });

    assert!(!is_mounted(&window, floating), "a new buffer does not inherit the old one's list");
}

#[test]
fn a_state_attached_in_a_mode_survives_a_push_and_comes_off_when_its_mode_is_popped() {
    let mut window = make_window();
    let focus_id = window.main_focus_id();
    apply(
        &mut window,
        WindowOp::PushMode { focus_id, mode: ModeId::new(OTHER_WIDGET_ALT_MODE_ID) },
    );
    let id = attach_tally(&mut window, Lifetime::WhileInMode);

    apply(&mut window, WindowOp::PushMode { focus_id, mode: ModeId::new(OTHER_WIDGET_MODE_ID) });
    assert!(is_attached(&window, id), "a pushed mode quiets it");
    assert!(live_ids(&window).is_empty());

    apply(&mut window, WindowOp::PopMode { focus_id });
    assert_eq!(live_ids(&window), vec![id]);

    apply(&mut window, WindowOp::PopMode { focus_id });
    assert!(!is_attached(&window, id));
    assert_eq!(window.detached_states.len(), 1, "its state waits for `detached`");
}

#[test]
fn setting_a_mode_ends_an_attachment_made_in_it_even_when_it_is_the_same_mode() {
    let mut window = make_window();
    let focus_id = window.main_focus_id();
    let paused = attach_tally(&mut window, Lifetime::WhileInMode);
    apply(
        &mut window,
        WindowOp::PushMode { focus_id, mode: ModeId::new(OTHER_WIDGET_ALT_MODE_ID) },
    );

    apply(&mut window, WindowOp::SetMode { focus_id, mode: ModeId::new(OTHER_WIDGET_MODE_ID) });
    assert!(!is_attached(&window, paused), "a set back to its mode does not revive it");

    let live = attach_tally(&mut window, Lifetime::WhileInMode);
    apply(&mut window, WindowOp::SetMode { focus_id, mode: ModeId::new(OTHER_WIDGET_MODE_ID) });
    assert!(!is_attached(&window, live));
    assert_eq!(window.detached_states.len(), 2);
}

#[test]
fn a_state_attached_in_a_mode_outlives_focus_and_one_attached_while_focused_does_not() {
    let mut window = make_window();
    let docked = WidgetId::from_raw(4545);
    dock_other_widget(&mut window, docked);
    let in_mode = attach_tally(&mut window, Lifetime::WhileInMode);
    let focused = attach_tally(&mut window, Lifetime::WhileFocusedInMode);

    apply(&mut window, WindowOp::SetFocus { focus_id: FocusId::new(docked) });

    assert!(is_attached(&window, in_mode));
    assert!(!is_attached(&window, focused));
    let focus_id = window.main_focus_id();
    apply(&mut window, WindowOp::SetFocus { focus_id });
    assert_eq!(live_ids(&window), vec![in_mode], "live again once its host has focus back");
}

#[test]
fn a_state_attached_until_detached_is_live_in_every_mode_until_its_host_goes() {
    let mut window = make_window();
    let docked = WidgetId::from_raw(4545);
    dock_other_widget(&mut window, docked);
    window.set_focus_existing(FocusId::new(docked)).expect("docked widget is focusable");
    let host = window.focused_widget();
    let id = AttachmentId::next();
    let attached = Attached::state(id, host.id, host.mode, Lifetime::UntilDetached, Tally(0));
    assert!(window.attach(attached));

    let focus_id = host.id;
    apply(&mut window, WindowOp::SetMode { focus_id, mode: ModeId::new(OTHER_WIDGET_ALT_MODE_ID) });
    assert_eq!(live_ids(&window), vec![id]);

    apply(&mut window, WindowOp::RemoveWidget { widget_id: docked });
    assert!(!is_attached(&window, id));
    assert_eq!(window.detached_states.len(), 1);
}

#[test]
fn only_a_mode_bound_attachment_is_dropped_for_a_host_that_has_changed_mode() {
    let mut window = make_window();
    let host = window.main_widget_info();
    window.set_mode_for(host.id, ModeId::new(OTHER_WIDGET_ALT_MODE_ID)).unwrap();

    let attach =
        |lifetime| Attached::state(AttachmentId::next(), host.id, host.mode, lifetime, Tally(0));

    assert!(!window.attach(attach(Lifetime::WhileInMode)));
    assert!(window.attach(attach(Lifetime::UntilDetached)));
}

#[test]
fn the_newest_attachment_lies_on_top() {
    let mut window = make_window();
    let older = attach_tally(&mut window, Lifetime::WhileInMode);
    let floating = mount_floating(&mut window);
    let newer = attach_tally(&mut window, Lifetime::WhileInMode);

    let order: Vec<AttachmentId> = window.live_attachments().map(|it| it.id).collect();

    assert_eq!(order.len(), 3);
    assert_eq!((order[0], order[2]), (older, newer));
    assert_eq!(window.attachments[1].floating_widget(), Some(floating.widget_id()));
}

#[test]
fn a_handle_reaches_and_detaches_its_attachment() {
    let mut window = make_window();
    let id = attach_tally(&mut window, Lifetime::UntilDetached);

    let f: crate::window::commands::ReachFn = Box::new(|any| {
        any.downcast_mut::<Tally>().expect("a tally").0 += 1;
    });
    apply(&mut window, WindowOp::WithAttachment { id, f });
    assert_eq!(window.attachment::<Tally>(id).map(|tally| tally.0), Some(1));

    apply(&mut window, WindowOp::Detach { id });
    assert!(window.attachment::<Tally>(id).is_none());
    assert_eq!(window.detached_states.len(), 1);
}

#[test]
fn an_attachment_is_readable_while_its_widget_is_in_flight() {
    let mut window = make_window();
    let id = attach_tally(&mut window, Lifetime::WhileInMode);
    let main = window.main_widget_id();

    let seen = lifted(&mut window, main, |ctx| {
        ctx.attachment(crate::attachment::AttachmentHandle::<Tally>::new(id)).is_some()
    });

    assert_eq!(seen, Some(true));
}

#[test]
fn push_and_pop_mode_updates_active_mode() {
    let mut window = make_window();
    let focus_id = window.main_focus_id();

    assert_eq!(window.get_active_mode(), ModeId::new(OTHER_WIDGET_MODE_ID));
    window.push_mode_for(focus_id, ModeId::new(OTHER_WIDGET_ALT_MODE_ID)).unwrap();
    assert_eq!(window.get_active_mode(), ModeId::new(OTHER_WIDGET_ALT_MODE_ID));

    let popped = window.pop_mode_for(focus_id).unwrap();
    assert_eq!(popped, Some(ModeId::new(OTHER_WIDGET_ALT_MODE_ID)));
    assert_eq!(window.get_active_mode(), ModeId::new(OTHER_WIDGET_MODE_ID));
}

fn recorded_window() -> (Window, Arc<crate::test::engine::Recorder>) {
    let recorder = Arc::new(crate::test::engine::Recorder::default());
    let window = Window::new(
        100,
        40,
        FocusEntry::new::<OtherWidgetMode>(OtherWidget),
        recorder.clone(),
        None,
        None,
        ClientEnv::default(),
        test_env(),
    );
    (window, recorder)
}

#[test]
fn a_push_a_set_and_a_pop_each_announce_the_mode_they_leave_and_enter() {
    let (mut window, recorder) = recorded_window();
    let focus_id = window.main_focus_id();
    let (base, alt) = (ModeId::new(OTHER_WIDGET_MODE_ID), ModeId::new(OTHER_WIDGET_ALT_MODE_ID));

    window.push_mode_for(focus_id, alt).unwrap();
    window.pop_mode_for(focus_id).unwrap();
    window.set_mode_for(focus_id, alt).unwrap();

    let change = |from, to| ModeChange::new(window.id, focus_id.widget_id(), from, to);
    let announced = recorder.take_events::<ModeChanged>();
    assert_eq!(announced, [change(base, alt), change(alt, base), change(base, alt)]);
}

#[test]
fn a_mode_change_is_announced_in_its_window() {
    let (mut window, recorder) = recorded_window();
    let focus_id = window.main_focus_id();

    window.push_mode_for(focus_id, ModeId::new(OTHER_WIDGET_ALT_MODE_ID)).unwrap();

    let events = recorder.take();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].window(), Some(window.id));
}

#[test]
fn a_transition_that_leaves_the_mode_as_it_was_announces_nothing() {
    let (mut window, recorder) = recorded_window();
    let focus_id = window.main_focus_id();
    let base = ModeId::new(OTHER_WIDGET_MODE_ID);

    window.set_mode_for(focus_id, base).unwrap();
    window.push_mode_for(focus_id, base).unwrap();
    window.pop_mode_for(focus_id).unwrap();
    window.pop_mode_for(focus_id).unwrap();

    assert!(recorder.take_events::<ModeChanged>().is_empty());
}

#[test]
fn pop_mode_at_base_returns_none() {
    let mut window = make_window();
    let focus_id = window.main_focus_id();

    let popped = window.pop_mode_for(focus_id).unwrap();
    assert_eq!(popped, None);
    assert_eq!(window.get_active_mode(), ModeId::new(OTHER_WIDGET_MODE_ID));
}

// ----- Event dispatch -----

/// Main widget whose input handler queues one op: a docked [`Counter`].
#[derive(Default)]
struct QueueingWidget;

impl Renderable for QueueingWidget {
    type Mount = Focus;

    fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
}

impl Focusable for QueueingWidget {
    fn handle_input(&mut self, _input: &TerminalInput, ctx: &mut CtxMut<'_, Of<Self>>) {
        ctx.add_docked_render_only(Counter::default(), DockPosition::Bottom, 1, 50);
    }
}

const QUEUEING_MODE: &str = "test.window.queueing.mode";

struct QueueingWidgetMode;
impl crate::mode::Mode for QueueingWidgetMode {
    const ID: &'static str = QUEUEING_MODE;
    const TITLE: &'static str = "Queueing";
    const DESCRIPTION: &'static str = "Mode for the op-queueing test widget.";
    type Widget = QueueingWidget;
}

register_mode!(QueueingWidgetMode);

/// A listener that always fails, standing in for any handler that returns
/// `Err` after the input phase has already queued its ops.
struct FailingListener;

impl RunnableEventListener for FailingListener {
    fn handle_event(
        &self,
        _widget: Taken<'_>,
        _payload: &(dyn Any + Send + Sync),
    ) -> Result<(), EventListenerError> {
        Err(EventListenerError::HandlerFailed {
            event_name: "the event",
            source: anyhow::anyhow!("listener failed"),
            location: snafu::location!(),
        })
    }
}

/// A `EngineEnv` with empty registries. Built once — `GlobalRuntime::new`
/// loads the theme and language config from disk.
fn test_env() -> &'static EngineEnv {
    static ENV: OnceLock<EngineEnv> = OnceLock::new();
    ENV.get_or_init(|| crate::test::engine::env(EditorConfig::default()))
}

/// A key event, which `input_target` routes to the focused widget without
/// consulting the widget rects.
fn key_event(window_id: WindowId) -> AnyEvent {
    AnyEvent::new_in::<TerminalEvent>(
        window_id,
        TerminalInputEvent {
            input: crossterm::event::Event::Key(KeyEvent::new(
                crossterm::event::KeyCode::Char('a'),
                crossterm::event::KeyModifiers::NONE,
            )),
        },
    )
}

fn window_with_queueing_main() -> Window {
    Window::new(
        100,
        40,
        FocusEntry::new::<QueueingWidgetMode>(QueueingWidget),
        Arc::new(NoopDispatchSink),
        None,
        None,
        ClientEnv::default(),
        test_env(),
    )
}

fn counters(window: &Window) -> usize {
    read(window, |ctx| ctx.read_all::<Counter>().count())
}

#[test]
fn dispatch_applies_queued_ops() {
    let mut window = window_with_queueing_main();
    let env = test_env();
    let dispatch = DispatchBus::new(Arc::new(NoopDispatchSink));

    let event = key_event(window.id);
    let (dispatched, ops) =
        window.dispatch_widget_event(&event, &CtxFactory::new(env, &dispatch, &NoWindows));
    assert!(dispatched.expect("no handler failed"), "the main widget took the key");
    apply_own(&mut window, ops, env);
    assert_eq!(counters(&window), 1, "the input handler's op applied");
}

#[test]
fn a_failing_listener_does_not_discard_queued_ops() {
    // The input handler mutated its widget through `&mut` before queueing, and
    // that edit cannot be rolled back — so dropping its ops would leave the
    // event half applied.
    let mut window = window_with_queueing_main();
    let env = test_env();
    let dispatch = DispatchBus::new(Arc::new(NoopDispatchSink));

    let main_id = window.main_widget_id();
    window.register_listener(TypeId::of::<TerminalEvent>(), main_id, Box::new(FailingListener));

    let event = key_event(window.id);
    let (dispatched, ops) =
        window.dispatch_widget_event(&event, &CtxFactory::new(env, &dispatch, &NoWindows));
    let Err(err) = dispatched else { panic!("the listener failed") };
    assert!(matches!(err, WindowEventDispatchError::Listener { .. }), "and is reported: {err}");
    apply_own(&mut window, ops, env);
    assert_eq!(counters(&window), 1, "but the queued op still applied");
}

/// Stands in for the engine's window map.
struct Lookup<'a>(Vec<&'a Window>);

impl WindowLookup for Lookup<'_> {
    fn window(&self, window_id: WindowId) -> Option<&Window> {
        self.0.iter().copied().find(|window| window.id == window_id)
    }
}

#[test]
fn a_picker_uses_its_origin_project_while_that_window_is_open() {
    let mut origin = make_window();
    origin.active_root = "/project".into();
    let mut picker = make_window();
    picker.active_root = "/elsewhere".into();
    picker.origin = OriginContext::new(origin.id, None);
    let bus = DispatchBus::new(Arc::new(NoopDispatchSink));
    for (windows, expected) in [(vec![&origin], &origin.active_root), (vec![], &picker.active_root)]
    {
        let lookup = Lookup(windows);
        let factory = CtxFactory::new(test_env(), &bus, &lookup);
        factory.in_window(&picker, |ctx| assert_eq!(ctx.origin_root(), expected));
    }
}

#[test]
fn a_picker_opens_panes_from_its_origin_while_that_window_is_open() {
    let mut origin = make_window();
    origin.client_env = ClientEnv::from_iter([("REX_BLOCK", "block:editor")]);
    let mut picker = make_window();
    picker.client_env = ClientEnv::from_iter([("REX_BLOCK", "block:float")]);
    picker.origin = OriginContext::new(origin.id, None);
    let multiplexer = Arc::new(RecordingMultiplexer::default());
    let env = env_with_multiplexer(EditorConfig::default(), multiplexer.clone());
    let bus = DispatchBus::new(Arc::new(NoopDispatchSink));
    for windows in [vec![&origin], vec![]] {
        let lookup = Lookup(windows);
        CtxFactory::new(&env, &bus, &lookup).in_window(&picker, |ctx| {
            Command::new("kdc").run_in_pane(ctx.read_only(), LaunchMode::NewPane).unwrap();
        });
    }

    let opened_from: Vec<_> = multiplexer.panes().into_iter().map(|pane| pane.client_env).collect();
    assert_eq!(opened_from, [origin.client_env, picker.client_env]);
}

fn any_char() -> KeyClaim {
    let outcome =
        WidgetActionOutcome::<Editor>::read_char(|_, _, _| Ok(WidgetActionOutcome::done()));
    outcome.into_claim().expect("it waits for a key")
}

#[test]
fn a_claim_waits_while_focus_is_away_and_ends_at_a_key_typed_there() {
    let mut window = make_window();
    let main = window.focused_widget().id();
    let action = ActionId::new("test.claim");
    window.claim_key(main, action, any_char());
    assert_eq!(window.claiming_action(), Some(action));

    for typed in [false, true] {
        let focus_id = FocusId::new(WidgetId::fresh());
        let widget = FloatingFocusEntry::new::<Widget2Mode>(Widget2);
        apply(&mut window, WindowOp::AddFloatingFocus { focus_id, widget, z_index: 10 });
        apply(&mut window, WindowOp::SetFocus { focus_id });
        assert_eq!(window.claiming_action(), None, "the float takes the keys");

        if typed {
            let key = KeyChord::from('x');
            let event = CrosstermEvent::Key(key.to_crossterm());
            let mode = window.focused_widget().mode();
            window.on_key(Some(key), event, &KeymapTrie::default(), mode, false);
        }
        apply(&mut window, WindowOp::RemoveWidget { widget_id: focus_id.widget_id() });
        assert_eq!(window.claiming_action().is_some(), !typed);
    }
}

#[test]
fn a_claim_starts_from_the_keys_that_fired_it_and_no_others() {
    let mut window = make_window();
    let main = window.focused_widget().id();
    let typed_so_far = |window: &mut Window| {
        window.claim_key(main, ActionId::new("test.claim"), any_char());
        window.take_claim().expect("just made").keys
    };
    let mut keymaps = KeymapRegistry::new();
    let layer = keymaps.push_layer(LayerId::new("test"), 0);
    layer.bind::<OtherWidgetMode>().func(|_| Ok(())).keys("z z");
    let trie = window.keymap(&keymaps);
    let key = KeyChord::from('z');
    let event = CrosstermEvent::Key(key.to_crossterm());
    window.on_key(Some(key), event, &trie, window.focused_widget().mode(), false);
    assert!(typed_so_far(&mut window).is_empty(), "`z` is unfinished, and fired nothing");

    let fired = PendingKeysSnapshot::new(vec![KeyChord::from('m')], NonZeroUsize::new(3));
    window.set_keys_in_flight(Some(fired.clone()));
    assert_eq!(typed_so_far(&mut window), fired);
}

#[test]
fn every_window_answers_with_its_own_pending_keys() {
    let mut typing = make_window();
    let idle = make_window();
    let idle_id = idle.id;
    typing.set_keys_in_flight(Some(PendingKeysSnapshot {
        keys: Vec::new(),
        count: NonZeroUsize::new(3),
    }));

    let env = test_env();
    let bus = DispatchBus::new(Arc::new(NoopDispatchSink));
    // Held aside by the engine for the call, so it answers from its own borrow.
    let lookup = Lookup(vec![&idle]);
    let factory = CtxFactory::new(env, &bus, &lookup);

    let ((own, other), _ops) = factory.in_window(&typing, |ctx| {
        (ctx.pending_keys().count, ctx.window_by_id(idle_id).expect("open").pending_keys().count)
    });

    assert_eq!(own, NonZeroUsize::new(3), "the window whose keys fired it");
    assert_eq!(other, None, "and not every window it asks about");
}

#[test]
fn a_handler_with_no_window_of_its_own_writes_into_a_named_one() {
    let mut window = make_window();
    let window_id = window.id;
    let env = test_env();
    let bus = DispatchBus::new(Arc::new(NoopDispatchSink));

    let ((), ops) = {
        let lookup = Lookup(vec![&window]);
        CtxFactory::new(env, &bus, &lookup).windowless(|ctx| {
            let mut target = ctx.window_by_id_mut(window_id).expect("the window is open");
            target.add_docked_render_only(Counter::default(), DockPosition::Bottom, 1, 1);
        })
    };

    assert_eq!(ops.len(), 1, "one queued write");
    assert_eq!(ops[0].0, window_id, "tagged with the window it is for");

    apply_own(&mut window, ops, env);
    assert_eq!(counters(&window), 1, "and it landed there");
}

#[test]
fn a_window_that_has_closed_cannot_be_written_into() {
    let window = make_window();
    let env = test_env();
    let bus = DispatchBus::new(Arc::new(NoopDispatchSink));

    // The lookup is what the engine still holds; this window is not in it.
    let lookup = Lookup(Vec::new());
    let (found, ops) = CtxFactory::new(env, &bus, &lookup)
        .windowless(|ctx| ctx.window_by_id_mut(window.id).is_some());

    assert!(!found, "nothing to write into");
    assert!(ops.is_empty(), "and nothing queued");
}

#[test]
fn writes_for_two_windows_are_kept_apart() {
    let first = make_window();
    let second = make_window();
    assert_ne!(first.id, second.id, "two windows");
    let env = test_env();
    let bus = DispatchBus::new(Arc::new(NoopDispatchSink));

    let lookup = Lookup(vec![&first, &second]);

    let ((), ops) = CtxFactory::new(env, &bus, &lookup).windowless(|ctx| {
        let mut dock = |id: WindowId, priority: u8| {
            ctx.window_by_id_mut(id).expect("open").add_docked_render_only(
                Counter::default(),
                DockPosition::Bottom,
                1,
                priority,
            );
        };
        dock(first.id, 1);
        dock(second.id, 1);
        dock(second.id, 2);
    });

    assert_eq!(ops.iter().filter(|(id, _)| *id == first.id).count(), 1);
    assert_eq!(ops.iter().filter(|(id, _)| *id == second.id).count(), 2);
}

#[test]
fn a_handler_reaches_its_own_window_while_the_engine_holds_it_aside() {
    // The engine holds this window aside, so the lookup cannot answer for it.
    let window = make_window();
    let window_id = window.id;
    let env = test_env();
    let dispatch = DispatchBus::new(Arc::new(NoopDispatchSink));

    let lookup = Lookup(Vec::new());

    let factory = CtxFactory::new(env, &dispatch, &lookup);
    let (answered, _ops) = factory.in_window(&window, |ctx| {
        ctx.window_by_id(window_id).map(|window| window.focused_widget().id())
    });

    assert_eq!(
        answered,
        Some(window.focused_widget().id()),
        "its own window, even though the lookup does not hold it"
    );
}

/// Counts the events sent through it.
#[derive(Default)]
struct CountingSink(std::sync::atomic::AtomicUsize);

impl crate::dispatch::DispatchSink for CountingSink {
    fn dispatch(&self, message: crate::dispatch::DispatchMessage) {
        if matches!(message, crate::dispatch::DispatchMessage::Event(_)) {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// Opens `path` at `line` in `window` the way `OpenFile` does, returning the buffer it shows.
fn open(
    window: &mut Window,
    sink: &Arc<CountingSink>,
    path: &std::path::Path,
    line: usize,
) -> BufferHandle {
    let env = test_env();
    let dispatch = DispatchBus::new(Arc::clone(sink) as Arc<dyn crate::dispatch::DispatchSink>);
    let lookup = Lookup(Vec::new());
    let factory = CtxFactory::new(env, &dispatch, &lookup);
    let url = url::Url::from_file_path(path).expect("absolute");
    let (opened, ops) = factory.in_window(window, |ctx| {
        crate::context::buffers::open_buffer_from_url_at(ctx, url, Some(line), None)
    });
    let ops = ops.into_iter().filter(|(id, _)| *id == window.id).map(|(_, op)| op).collect();
    window.apply_window_ops(ops, env).expect("ops apply");
    opened.expect("opened")
}

/// A scratch file holding `text`, removed when the guard drops.
fn scratch_file(text: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("scratch dir");
    let path = dir.path().join("main.rs");
    std::fs::write(&path, text).expect("write");
    (dir, path)
}

/// A second window, or the first again, opening a file that is open shows the buffer holding
/// it: reading the file again would leave two copies to drift apart.
#[test]
fn opening_an_open_file_shows_the_buffer_already_holding_it() {
    let (dir, path) = scratch_file("fn main() {}\nfn other() {}\n");
    let link = dir.path().join("link.rs");
    std::os::unix::fs::symlink(&path, &link).expect("symlink");
    let sink = Arc::new(CountingSink::default());
    let (mut first, mut second) = (make_window(), make_window());

    let held = open(&mut first, &sink, &path, 2);
    let again = open(&mut second, &sink, &path, 2);
    let linked = open(&mut first, &sink, &link, 2);

    assert_eq!(again.id(), held.id(), "the second window shares the buffer");
    assert_eq!(linked.id(), held.id(), "the same file through a link");
    assert_eq!(sink.0.load(std::sync::atomic::Ordering::Relaxed), 1, "opened once");
}

/// Goto definition, a grep hit or a reference in the file already shown opens it again with a
/// place to go: the window moves there and keeps the buffer, unsaved edits included.
#[test]
fn opening_the_shown_file_at_a_place_moves_there() {
    use crate::selection::Selection;

    let (_dir, path) = scratch_file("fn helper() {}\nfn main() { helper(); }\n");
    let sink = Arc::new(CountingSink::default());
    let mut window = make_window();
    let held = open(&mut window, &sink, &path, 2);
    env_buffer(&held).write().rope.insert(0, "// unsaved\n");

    let again = open(&mut window, &sink, &path, 2);

    assert_eq!(again.id(), held.id(), "the same buffer");
    assert!(env_buffer(&held).read().rope.to_string().starts_with("// unsaved"));
    assert_eq!(editor_mut(&mut window).document.selection(), &Selection::point(11));
}

/// Edit a file, open another in the same window, then go back: the edit is still there.
#[test]
fn a_file_switched_away_from_keeps_its_buffer_and_edits() {
    let (dir, path) = scratch_file("fn main() {}\n");
    let other = dir.path().join("other.rs");
    std::fs::write(&other, "fn other() {}\n").expect("write");
    let sink = Arc::new(CountingSink::default());
    let mut window = make_window();
    let edited = open(&mut window, &sink, &path, 1);
    edit(editor_mut(&mut window), 0, 0, Some("// unsaved\n"));
    let epoch = env_buffer(&edited).read().history.mutation_epoch();
    let edited_id = edited.id();
    drop(edited);

    drop(open(&mut window, &sink, &other, 1));
    let again = open(&mut window, &sink, &path, 1);

    assert_eq!(again.id(), edited_id, "the same buffer");
    let buffer = env_buffer(&again);
    let buffer = buffer.read();
    assert!(buffer.rope.to_string().starts_with("// unsaved"));
    assert_eq!(buffer.history.mutation_epoch(), epoch, "and its history");
}

fn env_buffer(handle: &BufferHandle) -> SharedBuffer {
    test_env().buffers().get_from_handle(handle)
}

/// Two windows showing one buffer, each with its own editor.
fn two_windows_on(text: &str) -> (Window, Window) {
    let env = test_env();
    let buffer = crate::buffer::core::Buffer::builder()
        .from_rope("follow-test", ropey::Rope::from_str(text))
        .build()
        .expect("memory buffer");
    let handle = env.buffers().insert(buffer);
    let buffer = env.buffers().get_from_handle(&handle);
    let open = |handle: BufferHandle| {
        Window::new_with_active_buffer(
            80,
            24,
            buffer.clone(),
            handle,
            Arc::new(NoopDispatchSink),
            None,
            None,
            ClientEnv::default(),
            env,
        )
    };
    (open(handle.clone()), open(handle))
}

fn editor_mut(window: &mut Window) -> &mut Editor {
    let main_id = window.main_widget_id();
    window.widget_any_mut(main_id).and_then(|any| any.downcast_mut::<Editor>()).expect("editor")
}

/// `editor` changes `from..to` of its buffer to `text`; returns what the buffer announces.
fn edit(editor: &mut Editor, from: usize, to: usize, text: Option<&str>) -> Vec<BufferEdit> {
    let txn = {
        let buffer = editor.document.buffer.read();
        crate::transaction::Transaction::change(
            &buffer.rope,
            [(from, to, text.map(Into::into))].into_iter(),
        )
    };
    assert!(editor.apply_change(txn, &test_env().live_config().load().runtime));
    editor.document.buffer.write().take_pending_edits()
}

#[test]
fn a_sibling_view_survives_a_shrink_past_its_cursor() {
    use crate::selection::Range;
    use crate::selection::Selection;

    let (mut a, mut b) = two_windows_on("hello world");
    editor_mut(&mut a).set_selection(Selection::point(8));
    editor_mut(&mut b).set_selection(Selection::single(10, 11));

    let edits = edit(editor_mut(&mut a), 0, 8, None);
    assert_eq!(editor_mut(&mut a).document.selection().primary(), Range::point(0));
    assert!(!a.follow_edits(&edits), "the author's editor moved itself");
    assert!(b.follow_edits(&edits));

    assert_eq!(editor_mut(&mut a).document.selection().primary(), Range::point(0));
    let b = editor_mut(&mut b);
    let rope = b.document.buffer.read().rope.clone();
    assert_eq!(rope.to_string(), "rld");
    assert_eq!(
        b.document.selection().primary().cursor(rope.slice(..)),
        2,
        "still on the `d`, read against the shorter text"
    );
}

#[test]
fn a_sibling_cursor_never_lands_inside_a_grapheme() {
    use crate::graphemes::ensure_grapheme_boundary_prev;
    use crate::selection::Selection;

    let (mut a, mut b) = two_windows_on("abc");
    editor_mut(&mut b).set_selection(Selection::point(1));

    // Two chars for two chars: mapping keeps the cursor's offset, between `e` and its accent.
    assert!(b.follow_edits(&edit(editor_mut(&mut a), 0, 2, Some("e\u{301}"))));

    let b = editor_mut(&mut b);
    let rope = b.document.buffer.read().rope.clone();
    let head = b.document.selection().primary().head;
    let boundary = ensure_grapheme_boundary_prev(rope.slice(..), head);
    assert_eq!(head, boundary, "the cursor splits `e\u{301}`");
}

#[test]
fn a_sibling_view_anchor_follows_an_edit_above_it() {
    use crate::tui::widget::document::ViewPosition;

    let (mut a, mut b) = two_windows_on("one\ntwo\nthree\n");
    let view = ViewPosition { anchor: 8, ..ViewPosition::default() };
    editor_mut(&mut b).document.set_view(view);

    assert!(b.follow_edits(&edit(editor_mut(&mut a), 0, 0, Some("zero\n"))));

    assert_eq!(
        editor_mut(&mut b).document.saved_view().anchor,
        13,
        "the view still starts at `three`"
    );
}
