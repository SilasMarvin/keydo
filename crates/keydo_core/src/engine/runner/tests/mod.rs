use std::any::TypeId;
use std::fs;
use std::num::NonZeroUsize;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;
use std::time::SystemTime;

use crossterm::event::KeyEvent;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ropey::Rope;

use super::*;
use crate::action::Action;
use crate::action::WidgetActionIn;
use crate::action::WidgetActionOutcome;
use crate::action::WidgetTarget;
use crate::action::registry::ActionRegistry;
use crate::action::registry::ActionRegistryBuilder;
use crate::attachment::Attachment;
use crate::attachment::AttachmentFlow;
use crate::attachment::AttachmentHandle;
use crate::attachment::AttachmentTarget;
use crate::attachment::Lifetime;
use crate::buffer::core::BufferBuilder;
use crate::buffer::core::BufferSource;
use crate::buffer::core::FileLoad;
use crate::buffer::disk::Basis;
use crate::buffer::disk::DiskChange;
use crate::buffer::disk::FileStamp;
use crate::buffer::disk::check_disk;
use crate::buffer::events::BufferRefreshed;
use crate::buffer::events::Retarget;
use crate::buffer::save::AfterSave;
use crate::buffer::shared::SharedBuffer;
use crate::buffer::store::BufferHandle;
use crate::buffer::store::canonical;
use crate::catalog::Catalogs;
use crate::command::CommandExt;
use crate::config::EditorConfig;
use crate::context::Ctx;
use crate::context::CtxMut;
use crate::context::EngineParts;
use crate::context::Global;
use crate::context::InWindow;
use crate::context::Of;
use crate::dispatch::Timer;
use crate::engine::ClientFuture;
use crate::event::Event;
use crate::format::FormatReply;
use crate::format::FormatRequest;
use crate::format::Formatter;
use crate::keymap::Binding;
use crate::keymap::KeyScope;
use crate::keymap::KeySequence;
use crate::keymap::KeymapMatch;
use crate::keymap::KeymapRegistry;
use crate::keymap::KeymapTrie;
use crate::keymap::LayerId;
use crate::keymap::ParamsSource;
use crate::live_config::LiveConfig;
use crate::mode::Mode;
use crate::multiplexer::LaunchMode;
use crate::notification::NotificationLevel;
use crate::plugin::Plugin;
use crate::plugin::registrar::PluginRegistrar;
use crate::plugin::wrapper::PluginWrapper;
use crate::plugin::wrapper::RunnablePlugin;
use crate::provider::Registry;
use crate::register_mode;
use crate::runtime::GlobalRuntime;
use crate::settings::SettingAction;
use crate::syntax::LanguageRegistry;
use crate::syntax::config::LanguageConfig;
use crate::term::KeyCode;
use crate::term::KeyModifiers;
use crate::term::TerminalInput;
use crate::test::engine;
use crate::test::engine::RecordingMultiplexer;
use crate::theme::NOCTIS_BORDO;
use crate::transaction::Transaction;
use crate::tui::widget::DockPosition;
use crate::tui::widget::DockedEntry;
use crate::tui::widget::Floatable;
use crate::tui::widget::Focus;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::Focusable;
use crate::tui::widget::RenderOnly;
use crate::tui::widget::RenderOnlyEntry;
use crate::tui::widget::Renderable;
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::events::SelectionChanged;
use crate::window::WindowOp;

const WINDOW: WindowId = WindowId::new(1);
const OTHER_WINDOW: WindowId = WindowId::new(2);
const CLOSED_WINDOW: WindowId = WindowId::new(7);

fn test_env() -> EngineEnv {
    engine::env(EditorConfig::default())
}

/// A runner with no windows, and the channel its dispatches land on.
fn test_runner() -> (Runner, mpsc::UnboundedReceiver<EngineMsg>) {
    let (env, writer) = engine::env_and_writer(EditorConfig::default());
    runner_on(env, writer.into_inner())
}

fn runner_on(
    env: EngineEnv,
    writer: LiveConfigWriter,
) -> (Runner, mpsc::UnboundedReceiver<EngineMsg>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let actions = ActionRegistryBuilder::new().finish();
    let plugins =
        PluginRegistry::new(Vec::new(), &actions, &Registry::default()).expect("no plugins");
    (Runner::new(env, writer, plugins, tx, None).expect("runner"), rx)
}

/// `env` sharing its buffers and config, with `keymaps` bound and `actions` registered.
fn reassembled(env: &EngineEnv, keymaps: KeymapRegistry, actions: ActionRegistry) -> EngineEnv {
    EngineEnv::new(EngineParts {
        buffers: Arc::clone(env.buffers()),
        live_config: env.live_config().clone(),
        actions: Arc::new(actions),
        keymaps: Arc::new(keymaps),
        render: Arc::clone(env.render()),
        globals: env.globals().clone(),
        server_snapshot: env.server_snapshot().clone(),
        watcher: env.watcher().clone(),
        cwd: env.cwd().to_path_buf(),
    })
}

fn remove(widget_id: u64) -> WindowOp {
    WindowOp::RemoveWidget { widget_id: WidgetId::from_raw(widget_id) }
}

#[test]
fn writes_are_grouped_by_the_window_they_are_for() {
    let grouped = group_by_window(vec![
        (WINDOW, remove(10)),
        (OTHER_WINDOW, remove(20)),
        (WINDOW, remove(11)),
    ]);

    assert_eq!(grouped.len(), 2, "two windows");
    assert_eq!(grouped[0].0, WINDOW);
    assert_eq!(grouped[1].0, OTHER_WINDOW);
}

#[test]
fn a_window_keeps_the_order_its_writes_were_queued_in() {
    let grouped = group_by_window(vec![
        (WINDOW, remove(10)),
        (OTHER_WINDOW, remove(20)),
        (WINDOW, remove(11)),
    ]);

    let first = &grouped[0].1;
    assert_eq!(first.len(), 2);
    assert!(
        matches!(first[0], WindowOp::RemoveWidget { widget_id } if widget_id == WidgetId::from_raw(10))
    );
    assert!(
        matches!(first[1], WindowOp::RemoveWidget { widget_id } if widget_id == WidgetId::from_raw(11))
    );
}

#[test]
fn an_action_for_a_window_that_has_closed_is_dropped_quietly() {
    let (mut runner, mut dispatched) = test_runner();
    let invocation = ActionInvocation::new(ActionId::new("test.absent"), ParamsSource::Unit, None);
    let bus = runner.bus();

    let outcome = runner.run_action_invocation(CLOSED_WINDOW, &invocation, &bus);

    assert!(outcome.is_ok(), "dropped, not failed: {outcome:?}");
    assert!(dispatched.try_recv().is_err(), "and nobody was told");
}

#[test]
fn queued_writes_for_a_window_that_has_closed_are_dropped() {
    let (mut runner, _dispatched) = test_runner();

    let applied = runner.apply_queued_ops(vec![(
        CLOSED_WINDOW,
        WindowOp::RemoveWidget { widget_id: WidgetId::from_raw(1) },
    )]);

    assert!(applied.is_ok(), "a window that is gone is not a failure: {applied:?}");
    assert!(runner.written_to.is_empty(), "and nothing is marked for repaint");
}

/// A client that takes every frame and request and shows nothing.
struct Unseen;

impl WindowClient for Unseen {
    fn render(&mut self, _frame: Frame) -> ClientFuture<'_> {
        Box::pin(async { Ok(()) })
    }

    fn exit(&mut self) -> ClientFuture<'_> {
        Box::pin(async { Ok(()) })
    }

    fn write_terminal(&mut self, _bytes: Vec<u8>) -> ClientFuture<'_> {
        Box::pin(async { Ok(()) })
    }
}

/// A window in the map, with a client nothing renders to.
fn open_window(runner: &mut Runner) -> WindowId {
    let handle = runner
        .env
        .buffers()
        .insert(BufferBuilder::new().scratch("scratch").build().expect("scratch buffer"));
    open_window_on(runner, handle)
}

/// A window in the map showing the buffer `handle` holds.
fn open_window_on(runner: &mut Runner, handle: BufferHandle) -> WindowId {
    open_window_with(runner, handle, Box::new(Unseen))
}

/// A window on `handle` whose frames and requests go to `client`.
fn open_window_with(
    runner: &mut Runner,
    handle: BufferHandle,
    client: Box<dyn WindowClient>,
) -> WindowId {
    let buffer = runner.env.buffers().get_from_handle(&handle);
    let window = Window::new_with_active_buffer(
        80,
        24,
        buffer,
        handle,
        runner.dispatch_sink.clone(),
        None,
        None,
        ClientEnv::default(),
        &runner.env,
    );
    let window_id = window.id();
    runner.windows.insert(window_id, WindowState { window, client });
    window_id
}

/// What a [`Recording`] client was asked to do, in order.
#[derive(Debug, Clone, PartialEq)]
enum Asked {
    /// A frame, and whether its first cell is an `x`.
    Render {
        starts_with_x: bool,
    },
    /// To exit, and whether `WindowClosed` was already queued when it was asked.
    Exit {
        closed_announced: bool,
    },
    Write(Vec<u8>),
}

/// A client that notes what it is asked, under its own name.
struct Recording {
    name: &'static str,
    asked: Arc<Mutex<Vec<(&'static str, Asked)>>>,
    sink: Arc<RunnerDispatchSink>,
}

impl Recording {
    fn note(&self, asked: Asked) {
        self.asked.lock().expect("asked").push((self.name, asked));
    }
}

impl WindowClient for Recording {
    fn render(&mut self, frame: Frame) -> ClientFuture<'_> {
        let starts_with_x = frame.cells.content.first().is_some_and(|cell| cell.symbol() == "x");
        self.note(Asked::Render { starts_with_x });
        Box::pin(async { Ok(()) })
    }

    fn exit(&mut self) -> ClientFuture<'_> {
        let closed_announced = self.sink.unhandled.lock().events.iter().any(|sent| {
            matches!(&sent.message, DispatchMessage::Event(event)
                if event.event_type() == TypeId::of::<WindowClosed>())
        });
        self.note(Asked::Exit { closed_announced });
        Box::pin(async { Ok(()) })
    }

    fn write_terminal(&mut self, bytes: Vec<u8>) -> ClientFuture<'_> {
        self.note(Asked::Write(bytes));
        Box::pin(async { Ok(()) })
    }
}

type AskedLog = Arc<Mutex<Vec<(&'static str, Asked)>>>;

/// A [`Recording`] client named `name` for `runner`, noting into `asked`.
fn recording(runner: &Runner, name: &'static str, asked: &AskedLog) -> Box<Recording> {
    Box::new(Recording { name, asked: Arc::clone(asked), sink: Arc::clone(&runner.dispatch_sink) })
}

/// `action` from `window_id`, as a handler on the loop sends it.
fn client_action(window_id: WindowId, action: ClientAction) -> VecDeque<EngineMsg> {
    let message = DispatchMessage::ClientAction { window_id, action };
    VecDeque::from([EngineMsg::Dispatch { message }])
}

#[tokio::test]
async fn an_action_that_changes_the_screen_sends_the_window_a_frame() {
    let (mut runner, window_id, _log, _dispatched) = noting_runner(&[("a", &[Then::Edit])]);
    let asked = AskedLog::default();
    let client = recording(&runner, "only", &asked);
    runner.windows.get_mut(&window_id).expect("open").client = client;

    run_batch(&mut runner, keys(window_id, "a")).await;

    let asked = asked.lock().expect("asked").clone();
    assert_eq!(asked.last(), Some(&("only", Asked::Render { starts_with_x: true })), "{asked:?}");
}

#[tokio::test]
async fn closing_a_window_announces_it_before_its_client_is_told_to_exit() {
    let (mut runner, _dispatched) = test_runner();
    let asked = AskedLog::default();
    let handle = memory_buffer(&runner, "hello");
    let client = recording(&runner, "closing", &asked);
    let window_id = open_window_with(&mut runner, handle, client);

    let close = ClientAction::CloseWindow { id: window_id };
    run_batch(&mut runner, client_action(window_id, close)).await;

    let asked = asked.lock().expect("asked").clone();
    assert_eq!(asked, [("closing", Asked::Exit { closed_announced: true })]);
    assert!(!runner.windows.contains_key(&window_id), "and the window is gone");
}

#[tokio::test]
async fn a_terminal_write_reaches_only_the_client_of_the_window_it_came_from() {
    let (mut runner, _dispatched) = test_runner();
    let asked = AskedLog::default();
    let first = memory_buffer(&runner, "one");
    let first_client = recording(&runner, "first", &asked);
    let _first = open_window_with(&mut runner, first, first_client);
    let second = memory_buffer(&runner, "two");
    let second_client = recording(&runner, "second", &asked);
    let second = open_window_with(&mut runner, second, second_client);

    let write = ClientAction::WriteTerminal(b"\x1b]52;c;eA==\x07".to_vec());
    run_batch(&mut runner, client_action(second, write)).await;

    let writes: Vec<_> = asked
        .lock()
        .expect("asked")
        .iter()
        .filter(|(_, asked)| matches!(asked, Asked::Write(_)))
        .cloned()
        .collect();
    assert_eq!(writes, [("second", Asked::Write(b"\x1b]52;c;eA==\x07".to_vec()))]);
}

const FLOATING_MODE: &str = "test.runner.floating";

/// What has reached an [`FloatingProbe`].
#[derive(Default)]
struct ProbeHits {
    raw: AtomicUsize,
    poked: AtomicUsize,
    claimed: AtomicUsize,
    /// The count each poke and each claimed key came with, 0 for none.
    counts: Mutex<Vec<usize>>,
}

impl ProbeHits {
    fn note_count(&self, ctx: &CtxMut<'_, Of<FloatingProbe>>) {
        let count = ctx.pending_keys().count.map_or(0, NonZeroUsize::get);
        self.counts.lock().expect("not poisoned").push(count);
    }
}

struct FloatingProbe {
    hits: Arc<ProbeHits>,
}

impl Renderable for FloatingProbe {
    type Mount = Focus;

    fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
}

impl Floatable for FloatingProbe {
    fn place(&self, _ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        Some(Rect::new(0, 0, 4, 1))
    }
}

impl Focusable for FloatingProbe {
    fn handle_input(&mut self, _input: &TerminalInput, _ctx: &mut CtxMut<'_, Of<Self>>) {
        self.hits.raw.fetch_add(1, Ordering::SeqCst);
    }
}

struct FloatingMode;
impl Mode for FloatingMode {
    const ID: &'static str = FLOATING_MODE;
    const TITLE: &'static str = "Floating";
    const DESCRIPTION: &'static str = "Mode for the floating probe.";
    type Widget = FloatingProbe;
}

register_mode!(FloatingMode);

fn chord(c: char) -> KeyChord {
    KeyChord { code: KeyCode::Char(c), modifiers: KeyModifiers::empty() }
}

fn counting(counter: &Arc<AtomicUsize>) -> BindingInvocation {
    let counter = Arc::clone(counter);
    BindingInvocation::Inline(Arc::new(move |_ctx| {
        counter.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }))
}

/// Notes its name in the log, then does what the table lists for that name.
struct Note;

impl Action for Note {
    const ID: &'static str = "test.runner.note";
    const TITLE: &'static str = "Note";
    const DESCRIPTION: &'static str = "Notes a name and does what follows it.";
    const CATEGORY: &'static str = "test";
    type Params = String;
    type Target = WidgetTarget<Editor>;
}

fn note(name: &str) -> ActionInvocation {
    ActionInvocation::new(
        ActionId::of::<Note>(),
        ParamsSource::static_value(name.to_string()),
        Some(WidgetDispatch::Focused),
    )
}

/// Noted by name in the window it names, as a [`Note`] is.
struct Heard;

impl Event for Heard {
    type Scope = InWindow;
    type Payload = String;
}

/// What a note does once it is in the log.
#[derive(Clone, Copy)]
enum Then {
    /// Dispatches the action that notes this name.
    Act(&'static str),
    /// Dispatches the event that notes this name.
    Tell(&'static str),
    /// Types into the window's buffer; the edit is noted as `edited` when it is announced.
    Edit,
    /// Dispatches the event that notes this name once it is due, at once, and lets it fire.
    After(&'static str),
    /// [`Then::After`], keeping the timer where the test can cancel it.
    Arm(&'static str, &'static Armed),
}

/// The timers a note armed, for a test to cancel.
type Armed = Mutex<Vec<Timer>>;

type Log = Arc<Mutex<Vec<String>>>;

/// The log, and what each name in it does next.
struct Notes {
    log: Log,
    then: AHashMap<&'static str, Vec<Then>>,
    buffer: SharedBuffer,
}

impl Notes {
    fn note(&self, name: &str, ctx: &mut CtxMut<'_, InWindow>) {
        let window_id = ctx.window_id();
        self.log.lock().expect("log").push(name.to_string());
        for then in self.then.get(name).into_iter().flatten() {
            match *then {
                Then::Act(name) => ctx.dispatch().dispatch_invocation_in(window_id, note(name)),
                Then::Tell(name) => {
                    ctx.dispatch().dispatch_event_in::<Heard>(window_id, name.to_string());
                }
                Then::After(name) => {
                    let heard = name.to_string();
                    ctx.dispatch()
                        .dispatch_event_in_after::<Heard>(window_id, Duration::ZERO, heard)
                        .detach();
                }
                Then::Arm(name, armed) => {
                    let heard = name.to_string();
                    let timer = ctx.dispatch().dispatch_event_in_after::<Heard>(
                        window_id,
                        Duration::ZERO,
                        heard,
                    );
                    armed.lock().expect("armed").push(timer);
                }
                Then::Edit => {
                    let mut buffer = self.buffer.write();
                    let epoch = buffer.history().mutation_epoch();
                    let typed = [(0, 0, Some("x".into()))].into_iter();
                    let changes = Transaction::change(buffer.rope(), typed);
                    buffer
                        .apply(changes.changes(), epoch, &LanguageRegistry::default())
                        .expect("typed");
                }
            }
        }
    }
}

/// A window whose editor notes each one-letter name in `then` when that key is pressed, every
/// note doing what is listed for it, and the log the notes go to.
fn noting_runner(
    then: &[(&'static str, &[Then])],
) -> (Runner, WindowId, Log, mpsc::UnboundedReceiver<EngineMsg>) {
    let (mut runner, mut dispatched) = test_runner();
    let handle = memory_buffer(&runner, "hello");
    let buffer = runner.env.buffers().get_from_handle(&handle);
    let window_id = open_window_on(&mut runner, handle);
    let window = &runner.windows.get(&window_id).expect("open").window;
    let editor = window.focused_widget();

    let mut keymaps = KeymapRegistry::default();
    let layer = keymaps.push_layer(LayerId::new("test"), 0);
    for (key, _) in then.iter().filter(|(name, _)| name.len() == 1) {
        layer.push_binding(Binding::new(
            KeyScope::Mode { widget_type: editor.widget_type(), mode: editor.mode() },
            KeySequence::new(key.chars().map(chord).collect::<Vec<_>>()),
            BindingInvocation::Action(note(key)),
        ));
    }

    let log = Log::default();
    let notes = Arc::new(Notes {
        log: Arc::clone(&log),
        then: then.iter().map(|(name, then)| (*name, then.to_vec())).collect(),
        buffer,
    });

    let listening = Arc::clone(&notes);
    let listen = BindingInvocation::Inline(Arc::new(move |ctx| {
        let (heard, edited) = (Arc::clone(&listening), Arc::clone(&listening));
        let editor = ctx.main_widget().typed::<Editor>().expect("an editor").handle();
        ctx.on::<Heard>().target(editor).call(
            move |_: &mut Editor,
                  told: &String,
                  ctx: &mut CtxMut<'_, Of<Editor>>|
                  -> anyhow::Result<()> {
                heard.note(told, &mut ctx.in_window_mut());
                Ok(())
            },
        );
        ctx.on::<BufferEdited>().target(editor).call(
            move |_: &mut Editor,
                  _: &BufferEdit,
                  _: &mut CtxMut<'_, Of<Editor>>|
                  -> anyhow::Result<()> {
                edited.log.lock().expect("log").push("edited".to_string());
                Ok(())
            },
        );
        Ok(())
    }));
    let bus = runner.bus();
    runner.run_keybind(window_id, listen, &bus).expect("the listeners register");
    // Off the loop here, so the selection the window's first settle announced went this way.
    while dispatched.try_recv().is_ok() {}

    let mut actions = ActionRegistryBuilder::new();
    actions
        .register_widget_action::<Note>(None, move |_, name, ctx| {
            notes.note(name, &mut ctx.in_window_mut());
            Ok(WidgetActionOutcome::done())
        })
        .expect("note registers");
    let actions = actions.finish();
    runner.env = reassembled(&runner.env, keymaps, actions);

    (runner, window_id, log, dispatched)
}

fn keys(window_id: WindowId, keys: &str) -> VecDeque<EngineMsg> {
    keys.chars()
        .map(|c| {
            let key = KeyEvent::from(crossterm::event::KeyCode::Char(c));
            EngineMsg::Input { window_id, event: CrosstermEvent::Key(key) }
        })
        .collect()
}

/// Handles `batch` as the run loop does, on the loop.
async fn run_batch(runner: &mut Runner, batch: VecDeque<EngineMsg>) {
    ON_LOOP.scope(runner.dispatch_sink.loop_id, runner.run_batch(batch)).await;
}

#[test]
fn nothing_queued_groups_to_nothing() {
    assert!(group_by_window(Vec::new()).is_empty());
}

/// Counts its settles, and queues a removal of `target` on each one while `writes` lasts.
struct Settler {
    settles: Arc<AtomicUsize>,
    target: WidgetId,
    writes: usize,
}

impl Renderable for Settler {
    type Mount = RenderOnly;

    fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
    fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
        self.settles.fetch_add(1, Ordering::SeqCst);
        if self.writes == 0 {
            return;
        }
        ctx.remove_widget(self.target);
        self.writes -= 1;
    }
}

/// Docks a [`Settler`] that removes `target` on its first `writes` settles.
fn dock_settler(
    runner: &mut Runner,
    window_id: WindowId,
    target: WidgetId,
    writes: usize,
) -> Arc<AtomicUsize> {
    let settles = Arc::new(AtomicUsize::new(0));
    let settler = Settler { settles: Arc::clone(&settles), target, writes };
    runner.windows.get_mut(&window_id).expect("open").window.add_docked_widget_with_id(
        WidgetId::from_raw(9090),
        DockedEntry::RenderOnly(RenderOnlyEntry::new(settler)),
        DockPosition::Bottom,
        1,
        50,
    );
    settles
}

fn memory_buffer(runner: &Runner, text: &str) -> BufferHandle {
    runner.env.buffers().insert(
        BufferBuilder::new().from_rope("follow", Rope::from_str(text)).build().expect("buffer"),
    )
}

/// Changes `from..to` of the buffer to `text` as an edit no window made.
fn buffer_edit(runner: &Runner, handle: &BufferHandle, from: usize, to: usize, text: &str) {
    let buffer = runner.env.buffers().get_from_handle(handle);
    let mut buffer = buffer.write();
    let epoch = buffer.history().mutation_epoch();
    let text = (!text.is_empty()).then(|| text.into());
    let changes = Transaction::change(buffer.rope(), [(from, to, text)].into_iter());
    buffer.apply(changes.changes(), epoch, &LanguageRegistry::default()).expect("applies");
}

/// Runs `read` with what a part in `window_id` reads.
fn reading<R>(
    runner: &Runner,
    window_id: WindowId,
    read: impl FnOnce(Ctx<'_, InWindow>) -> R,
) -> R {
    let bus = runner.bus();
    let factory = CtxFactory::new(&runner.env, &bus, &runner.windows);
    factory.read(&runner.windows.get(&window_id).expect("open").window, read)
}

fn cursor(runner: &Runner, window_id: WindowId) -> usize {
    reading(runner, window_id, |ctx| {
        let editor = ctx.read_main::<Editor>().expect("an editor");
        let rope = editor.document().buffer().read().rope().clone();
        editor.document().selection().primary().cursor(rope.slice(..))
    })
}

/// Shows `handle`'s buffer in the window, with the cursor at `at` when given.
fn show(runner: &mut Runner, window_id: WindowId, handle: &BufferHandle, at: Option<usize>) {
    let bus = runner.bus();
    let ops = {
        let factory = CtxFactory::new(&runner.env, &bus, &runner.windows);
        let window = &runner.windows.get(&window_id).expect("open").window;
        let show = |ctx: &mut CtxMut<'_, InWindow>| match at {
            Some(at) => {
                let at = crate::selection::Selection::point(at);
                ctx.set_active_buffer_with_selection(handle.clone(), at)
            }
            None => ctx.set_active_buffer(handle.clone()),
        };
        factory.in_window(window, show).1
    };
    runner.apply_queued_ops(ops).expect("applies");
    runner.settle_widgets(window_id);
}

#[tokio::test]
async fn a_buffer_opens_where_a_closed_window_left_it() {
    let (mut runner, _dispatched) = test_runner();
    let shared = memory_buffer(&runner, "one two three");
    let (here, there) = (open_window(&mut runner), open_window(&mut runner));
    show(&mut runner, there, &shared, Some(8));

    runner.close_window(there);
    show(&mut runner, here, &shared, None);

    assert_eq!(cursor(&runner, here), 8);
}

#[tokio::test]
async fn a_window_still_showing_a_buffer_does_not_move_where_another_left_it() {
    let (mut runner, _dispatched) = test_runner();
    let shared = memory_buffer(&runner, "one two three");
    let other = memory_buffer(&runner, "other");
    let (here, there) = (open_window(&mut runner), open_window(&mut runner));
    show(&mut runner, here, &shared, Some(8));
    show(&mut runner, here, &other, None);

    show(&mut runner, there, &shared, Some(4));
    buffer_edit(&runner, &shared, 0, 4, "");
    runner.announce_edits();
    show(&mut runner, here, &shared, None);

    assert_eq!(cursor(&runner, here), 4, "at `three`, which an edit moved");
}

fn announced_versions(dispatched: &mut mpsc::UnboundedReceiver<EngineMsg>) -> Vec<u64> {
    std::iter::from_fn(|| dispatched.try_recv().ok())
        .filter_map(|msg| match msg {
            EngineMsg::Dispatch { message: DispatchMessage::Event(event) } => {
                event.payload::<BufferEdited>().map(|edit| edit.version)
            }
            _ => None,
        })
        .collect()
}

fn announced<E: Event>(dispatched: &mut mpsc::UnboundedReceiver<EngineMsg>) -> Vec<E::Payload>
where
    E::Payload: Clone,
{
    std::iter::from_fn(|| dispatched.try_recv().ok())
        .filter_map(|msg| match msg {
            EngineMsg::Dispatch { message: DispatchMessage::Event(event) } => {
                event.payload::<E>().cloned()
            }
            _ => None,
        })
        .collect()
}

struct SetScrolloff;

impl Action for SetScrolloff {
    const ID: &'static str = "test.runner.set_scrolloff";
    const TITLE: &'static str = "Set Scrolloff";
    const DESCRIPTION: &'static str = "Sets the scrolloff.";
    const CATEGORY: &'static str = "test";
    type Params = u16;
    type Target = ();
}

impl SettingAction for SetScrolloff {
    fn apply(rows: &u16, config: &mut GlobalConfig) -> bool {
        let changed = config.editor.scrolloff != *rows;
        config.editor.scrolloff = *rows;
        changed
    }
}

struct ToggleSoftWrap;

impl Action for ToggleSoftWrap {
    const ID: &'static str = "test.runner.toggle_soft_wrap";
    const TITLE: &'static str = "Toggle Soft Wrap";
    const DESCRIPTION: &'static str = "Flips soft wrap.";
    const CATEGORY: &'static str = "test";
    type Params = ();
    type Target = ();
}

impl SettingAction for ToggleSoftWrap {
    fn apply(_: &(), config: &mut GlobalConfig) -> bool {
        config.editor.soft_wrap.enable = !config.editor.soft_wrap.enable;
        true
    }
}

struct SetTheme;

impl Action for SetTheme {
    const ID: &'static str = "test.runner.set_theme";
    const TITLE: &'static str = "Set Theme";
    const DESCRIPTION: &'static str = "Sets the theme.";
    const CATEGORY: &'static str = "test";
    type Params = String;
    type Target = ();
}

impl SettingAction for SetTheme {
    fn apply(name: &String, config: &mut GlobalConfig) -> bool {
        config.theme.name = name.clone();
        true
    }
}

/// A runner on a runtime of its own, so switching its theme leaves other tests' alone.
fn runner_with_own_runtime() -> (Runner, mpsc::UnboundedReceiver<EngineMsg>) {
    let runtime = Arc::new(GlobalRuntime::built_in().expect("runtime"));
    let env = test_env();
    let config = Arc::clone(&env.live_config().load().config);
    let (live_config, writer) = LiveConfig::new(config, runtime);
    runner_on(env.with_live_config(live_config), writer)
}

#[tokio::test]
async fn a_changed_setting_is_what_handlers_read_next() {
    let (mut runner, _dispatched) = test_runner();

    let changed = runner.configure(&SettingChange::new::<ToggleSoftWrap>(()));

    assert!(changed.expect("configures"));
    assert!(runner.env.live_config().load().config.editor.soft_wrap.enable);
}

#[tokio::test]
async fn a_setting_set_to_what_it_is_changes_nothing() {
    let (mut runner, _dispatched) = test_runner();
    let before = runner.env.live_config().load();
    let scrolloff = before.config.editor.scrolloff;

    let changed = runner.configure(&SettingChange::new::<SetScrolloff>(scrolloff));

    assert!(!changed.expect("configures"));
    assert!(Arc::ptr_eq(&runner.env.live_config().load(), &before));
}

#[tokio::test]
async fn a_changed_setting_settles_every_window() {
    let (mut runner, _dispatched) = test_runner();
    let first = open_window(&mut runner);
    let second = open_window(&mut runner);
    let first_settles = dock_settler(&mut runner, first, WidgetId::from_raw(4242), 0);
    let second_settles = dock_settler(&mut runner, second, WidgetId::from_raw(4242), 0);

    runner.configure(&SettingChange::new::<ToggleSoftWrap>(())).expect("configures");

    assert_eq!(first_settles.load(Ordering::SeqCst), 1);
    assert_eq!(second_settles.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_new_theme_replaces_the_runtime_on_the_same_languages() {
    let (mut runner, _dispatched) = runner_with_own_runtime();
    let before = runner.env.live_config().load();

    let theme = SettingChange::new::<SetTheme>(NOCTIS_BORDO.to_string());
    runner.configure(&theme).expect("configures");

    let after = runner.env.live_config().load();
    assert_eq!(after.runtime.theme().name(), NOCTIS_BORDO);
    assert_eq!(after.config.theme.name, NOCTIS_BORDO);
    assert_eq!(after.revision, before.revision + 1);
    assert!(std::ptr::eq(after.runtime.languages(), before.runtime.languages()));
}

#[tokio::test]
async fn a_theme_that_does_not_load_leaves_the_config_and_runtime_as_they_were() {
    let (mut runner, _dispatched) = runner_with_own_runtime();
    let before = runner.env.live_config().load();

    let changed = runner.configure(&SettingChange::new::<SetTheme>("no_such_theme"));

    assert!(matches!(changed, Err(RunnerError::Reconfigure { .. })));
    assert!(Arc::ptr_eq(&runner.env.live_config().load(), &before));
}

#[tokio::test]
async fn a_removed_buffer_is_announced_closed_once() {
    let (mut runner, mut dispatched) = test_runner();
    let id = memory_buffer(&runner, "hello").id();

    runner.env.buffers().remove(id).expect("no handle is held");
    runner.flush_buffer_events();
    runner.flush_buffer_events();

    assert_eq!(announced::<BufferClosed>(&mut dispatched), [id]);
}

#[tokio::test]
async fn a_retargeted_buffer_is_announced_once() {
    let (mut runner, mut dispatched) = test_runner();
    let handle = memory_buffer(&runner, "");
    let file = crate::buffer::core::Buffer::from_rope_with_source(
        BufferSource::File { path: PathBuf::from("/work/a.rs"), load: FileLoad::Complete },
        Rope::new(),
        None,
    );
    let moved = runner.env.buffers().insert(file);

    runner.env.buffers().retarget(&[
        (handle.id(), PathBuf::from("/work/scratch.rs")),
        (moved.id(), PathBuf::from("/work/b.rs")),
    ]);
    runner.flush_buffer_events();
    runner.flush_buffer_events();

    let retarget =
        Retarget::new(moved.id(), PathBuf::from("/work/a.rs"), PathBuf::from("/work/b.rs"));
    assert_eq!(announced::<BufferRetargeted>(&mut dispatched), [retarget]);
}

fn file_buffer(runner: &Runner, path: &Path) -> BufferHandle {
    let buffer = BufferBuilder::new().from_file(path.to_path_buf()).build().expect("buffer");
    runner.env.buffers().insert(buffer)
}

#[tokio::test]
async fn the_directory_of_each_open_file_is_watched_until_it_closes() {
    let (mut runner, _dispatched) = test_runner();
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("watched.txt");
    fs::write(&path, "one\n").expect("write");
    let handle = file_buffer(&runner, &path);

    runner.flush_buffer_events();
    let watched = canonical(dir.path());
    assert!(runner.buffer_watcher.watches(&watched));

    let id = handle.id();
    drop(handle);
    runner.env.buffers().remove(id).expect("removed");
    runner.flush_buffer_events();
    assert!(!runner.buffer_watcher.watches(&watched));
}

/// The next thing the file watcher found, as the main loop would receive it, unwarned.
async fn next_disk_change(
    dispatched: &mut mpsc::UnboundedReceiver<EngineMsg>,
) -> (BufferId, DiskCheck) {
    let found = async {
        loop {
            match dispatched.recv().await.expect("the runner's channel is open") {
                EngineMsg::Disk { buffer_id, check } => return (buffer_id, check),
                EngineMsg::Dispatch { message: DispatchMessage::Event(event) } => {
                    assert!(!event.is::<UserNotification>(), "warned before the watcher found it");
                }
                _ => continue,
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), found).await.expect("the watcher saw it")
}

#[tokio::test]
async fn a_file_changed_on_disk_is_reloaded_into_its_buffer() {
    let (mut runner, mut dispatched) = test_runner();
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("watched.txt");
    fs::write(&path, "one\n").expect("write");
    let handle = file_buffer(&runner, &path);
    runner.flush_buffer_events();

    fs::write(&path, "three\n").expect("change it on disk");
    let (buffer_id, check) = next_disk_change(&mut dispatched).await;
    runner.settle_disk(buffer_id, check);

    let buffer = runner.env.buffers().get_from_handle(&handle);
    assert_eq!(buffer.read().rope(), "three\n");
    assert!(!buffer.read().is_modified());
    assert_eq!(announced::<BufferRefreshed>(&mut dispatched), [handle.id()]);
}

#[tokio::test]
async fn a_conflict_is_warned_about_once() {
    let (mut runner, mut dispatched) = test_runner();
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("watched.txt");
    fs::write(&path, "one\n").expect("write");
    let handle = file_buffer(&runner, &path);
    runner.flush_buffer_events();
    buffer_edit(&runner, &handle, 0, 0, "x");
    let stamp = FileStamp { modified: SystemTime::UNIX_EPOCH, len: 9 };

    runner.settle_disk(handle.id(), found(&runner, &handle, DiskChange::Conflicted { stamp }));
    runner.settle_disk(handle.id(), found(&runner, &handle, DiskChange::Conflicted { stamp }));

    assert_eq!(announced::<UserNotification>(&mut dispatched).len(), 1);
}

/// `change` as the watcher would find it in `handle`'s buffer now.
fn found(runner: &Runner, handle: &BufferHandle, change: DiskChange) -> DiskCheck {
    let basis = Basis::of(&runner.env.buffers().get_from_handle(handle).read()).expect("a file");
    DiskCheck::new(basis, change)
}

#[tokio::test]
async fn a_reload_that_lost_to_typing_warns_instead() {
    let (mut runner, mut dispatched) = test_runner();
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("watched.txt");
    fs::write(&path, "one\n").expect("write");
    let handle = file_buffer(&runner, &path);
    runner.flush_buffer_events();
    fs::write(&path, "twenty\n").expect("change it on disk");
    let (buffer_id, check) = next_disk_change(&mut dispatched).await;
    buffer_edit(&runner, &handle, 0, 0, "x");

    runner.settle_disk(buffer_id, check);

    let buffer = runner.env.buffers().get_from_handle(&handle);
    assert_eq!(buffer.read().rope(), "xone\n");
    assert_eq!(announced::<UserNotification>(&mut dispatched).len(), 1);
}

#[tokio::test]
async fn coming_back_to_the_editor_looks_at_every_open_file_again() {
    let (mut runner, mut dispatched) = test_runner();
    let window_id = open_window(&mut runner);
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("unwatched.txt");
    fs::write(&path, "one\n").expect("write");
    // Never followed, so no watcher sees the change.
    let handle = file_buffer(&runner, &path);
    fs::write(&path, "three\n").expect("change it on disk");

    runner.handle_term(window_id, CrosstermEvent::FocusGained).expect("routed");

    let (buffer_id, check) = next_disk_change(&mut dispatched).await;
    assert_eq!(buffer_id, handle.id());
    assert!(matches!(check.change, DiskChange::Changed(_)));
}

#[tokio::test]
async fn a_window_is_inactive_while_its_terminal_lacks_focus() {
    let (mut runner, _dispatched) = test_runner();
    let [here, there] = [open_window(&mut runner), open_window(&mut runner)];
    let active = |runner: &Runner| {
        [here, there].map(|id| runner.windows.get(&id).expect("open").window.is_active())
    };
    assert_eq!(active(&runner), [true, true], "until a terminal says otherwise");

    runner.handle_term(here, CrosstermEvent::FocusLost).expect("routed");
    assert_eq!(active(&runner), [false, true]);

    runner.handle_term(here, CrosstermEvent::FocusGained).expect("routed");
    assert_eq!(active(&runner), [true, true]);
}

/// What a look at `handle`'s file finds now, taken off the engine as the watcher takes it.
fn looked(runner: &Runner, handle: &BufferHandle) -> DiskCheck {
    let buffer = runner.env.buffers().get_from_handle(handle);
    thread::scope(|scope| scope.spawn(|| check_disk(&buffer)).join())
        .expect("looked")
        .expect("readable")
        .expect("changed")
}

/// An unwatched file changed twice on disk, each change looked at before either settles.
fn changed_twice(runner: &Runner, dir: &Path) -> (BufferHandle, [DiskCheck; 2]) {
    let path = dir.join("unwatched.txt");
    fs::write(&path, "one\n").expect("write");
    let handle = file_buffer(runner, &path);
    fs::write(&path, "twenty\n").expect("change it on disk");
    let first = looked(runner, &handle);
    fs::write(&path, "three hundred\n").expect("change it again");
    let second = looked(runner, &handle);
    (handle, [first, second])
}

#[tokio::test]
async fn changes_settled_in_order_end_on_the_newest_text() {
    let (mut runner, mut dispatched) = test_runner();
    let dir = tempfile::tempdir().expect("tempdir");
    let (handle, checks) = changed_twice(&runner, dir.path());

    for check in checks {
        runner.settle_disk(handle.id(), check);
    }
    let (buffer_id, check) = next_disk_change(&mut dispatched).await;
    runner.settle_disk(buffer_id, check);

    let buffer = runner.env.buffers().get_from_handle(&handle);
    assert_eq!(buffer.read().rope(), "three hundred\n");
}

#[tokio::test]
async fn changes_settled_out_of_order_end_on_the_newest_text() {
    let (mut runner, _dispatched) = test_runner();
    let dir = tempfile::tempdir().expect("tempdir");
    let (handle, checks) = changed_twice(&runner, dir.path());

    for check in checks.into_iter().rev() {
        runner.settle_disk(handle.id(), check);
    }

    let buffer = runner.env.buffers().get_from_handle(&handle);
    assert_eq!(buffer.read().rope(), "three hundred\n");
}

#[tokio::test]
async fn a_change_seen_twice_is_not_a_conflict_with_typing_after_it() {
    let (mut runner, mut dispatched) = test_runner();
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("unwatched.txt");
    fs::write(&path, "one\n").expect("write");
    let handle = file_buffer(&runner, &path);
    fs::write(&path, "twenty\n").expect("change it on disk");
    let (first, again) = (looked(&runner, &handle), looked(&runner, &handle));

    runner.settle_disk(handle.id(), first);
    buffer_edit(&runner, &handle, 0, 0, "x");
    runner.settle_disk(handle.id(), again);

    let buffer = runner.env.buffers().get_from_handle(&handle);
    assert_eq!(buffer.read().rope(), "xtwenty\n");
    assert!(announced::<UserNotification>(&mut dispatched).is_empty());
}

#[tokio::test]
async fn a_conflict_with_no_unsaved_changes_left_reloads_instead() {
    let (mut runner, mut dispatched) = test_runner();
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("unwatched.txt");
    fs::write(&path, "one\n").expect("write");
    let handle = file_buffer(&runner, &path);
    fs::write(&path, "twenty\n").expect("change it on disk");
    let stamp = FileStamp::of(&fs::metadata(&path).expect("stat")).expect("stamped");

    runner.settle_disk(handle.id(), found(&runner, &handle, DiskChange::Conflicted { stamp }));
    let (buffer_id, check) = next_disk_change(&mut dispatched).await;
    runner.settle_disk(buffer_id, check);

    let buffer = runner.env.buffers().get_from_handle(&handle);
    assert_eq!(buffer.read().rope(), "twenty\n");
    assert!(announced::<UserNotification>(&mut dispatched).is_empty());
}

#[tokio::test]
async fn a_deletion_seen_where_a_buffer_used_to_be_is_not_reported() {
    let (mut runner, mut dispatched) = test_runner();
    let dir = tempfile::tempdir().expect("tempdir");
    let (from, to) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    fs::write(&from, "one\n").expect("write");
    let handle = file_buffer(&runner, &from);
    let missing = found(&runner, &handle, DiskChange::Missing);
    fs::rename(&from, &to).expect("rename");
    runner.env.buffers().retarget(&[(handle.id(), to)]);

    runner.settle_disk(handle.id(), missing);

    assert!(runner.env.buffers().get_from_handle(&handle).read().exists());
    assert!(announced::<UserNotification>(&mut dispatched).is_empty());
}

#[tokio::test]
async fn a_deletion_warning_for_the_old_path_does_not_hide_one_for_the_new_path() {
    let (mut runner, mut dispatched) = test_runner();
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    fs::write(&from, "one").unwrap();
    let handle = file_buffer(&runner, &from);
    runner.flush_buffer_events();
    fs::remove_file(&from).unwrap();
    runner.settle_disk(handle.id(), found(&runner, &handle, DiskChange::Missing));
    assert_eq!(announced::<UserNotification>(&mut dispatched).len(), 1);

    fs::write(&to, "one").unwrap();
    runner.env.buffers().retarget(&[(handle.id(), to.clone())]);
    runner.env.buffers().get_from_handle(&handle).write().set_exists(true);
    runner.flush_buffer_events();
    fs::remove_file(&to).unwrap();
    runner.settle_disk(handle.id(), found(&runner, &handle, DiskChange::Missing));
    let warnings = announced::<UserNotification>(&mut dispatched);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].message.contains("b.txt"));
}

#[tokio::test]
async fn a_moved_file_is_watched_in_its_new_directory() {
    let (mut runner, _dispatched) = test_runner();
    let root = tempfile::tempdir().expect("tempdir");
    let (from, to) = (root.path().join("from"), root.path().join("to"));
    fs::create_dir(&from).expect("from");
    fs::create_dir(&to).expect("to");
    let handle = file_buffer(&runner, &from.join("a.txt"));
    runner.flush_buffer_events();
    assert!(runner.buffer_watcher.watches(&canonical(&from)));

    runner.env.buffers().retarget(&[(handle.id(), to.join("a.txt"))]);
    runner.flush_buffer_events();

    assert!(runner.buffer_watcher.watches(&canonical(&to)));
    assert!(!runner.buffer_watcher.watches(&canonical(&from)));
}

#[tokio::test]
async fn a_file_in_a_directory_deleted_and_put_back_is_still_followed() {
    let (mut runner, mut dispatched) = test_runner();
    let root = tempfile::tempdir().expect("tempdir");
    let sub = root.path().join("sub");
    fs::create_dir(&sub).expect("sub");
    fs::write(sub.join("a.txt"), "one\n").expect("write");
    let handle = file_buffer(&runner, &sub.join("a.txt"));
    runner.flush_buffer_events();

    fs::remove_dir_all(&sub).expect("delete");
    fs::create_dir(&sub).expect("back");
    fs::write(sub.join("a.txt"), "twenty\n").expect("write again");

    let buffer_id = loop {
        let (buffer_id, check) = next_disk_change(&mut dispatched).await;
        if matches!(check.change, DiskChange::Changed(_)) {
            break buffer_id;
        }
    };
    assert_eq!(buffer_id, handle.id());
}

#[tokio::test]
async fn a_buffer_becoming_modified_is_announced_once() {
    let (mut runner, mut dispatched) = test_runner();
    let handle = memory_buffer(&runner, "hello");

    buffer_edit(&runner, &handle, 0, 0, "a");
    runner.flush_buffer_events();
    buffer_edit(&runner, &handle, 0, 0, "b");
    runner.flush_buffer_events();

    assert_eq!(
        announced::<BufferModifiedChanged>(&mut dispatched),
        [ModifiedChange::new(handle.id(), true)]
    );
}

#[tokio::test]
async fn an_edit_is_followed_before_a_window_settles() {
    let (mut runner, _dispatched) = test_runner();
    let handle = memory_buffer(&runner, "d");
    let a = open_window_on(&mut runner, handle.clone());
    let b = open_window_on(&mut runner, handle.clone());
    buffer_edit(&runner, &handle, 0, 0, "hello worl");
    runner.flush_buffer_events();
    assert_eq!((cursor(&runner, a), cursor(&runner, b)), (10, 10));

    buffer_edit(&runner, &handle, 0, 6, "");
    runner.settle_widgets(b);
    runner.flush_buffer_events();

    assert_eq!(cursor(&runner, b), 4, "on the `d`, not clamped to the end and then moved");
}

#[tokio::test]
async fn every_window_showing_an_edited_buffer_is_marked_and_each_edit_announced_once() {
    let (mut runner, mut dispatched) = test_runner();
    let handle = memory_buffer(&runner, "hello");
    let a = open_window_on(&mut runner, handle.clone());
    let b = open_window_on(&mut runner, handle.clone());
    let elsewhere = open_window(&mut runner);

    buffer_edit(&runner, &handle, 0, 0, "a");
    runner.settle_widgets(elsewhere);
    buffer_edit(&runner, &handle, 0, 0, "b");
    runner.flush_buffer_events();

    assert!(runner.written_to.contains(&a) && runner.written_to.contains(&b));
    assert!(!runner.written_to.contains(&elsewhere), "it shows another buffer");
    assert_eq!(
        announced_versions(&mut dispatched),
        [1, 2],
        "the edit followed at the settle is announced with the next, in order"
    );
}

#[tokio::test]
async fn a_window_is_settled_again_after_what_its_settles_queued() {
    let (mut runner, _dispatched) = test_runner();
    let window_id = open_window(&mut runner);
    let doomed = WidgetId::from_raw(9091);
    runner.windows.get_mut(&window_id).expect("open").window.add_docked_widget_with_id(
        doomed,
        DockedEntry::RenderOnly(RenderOnlyEntry::new(Poked)),
        DockPosition::Bottom,
        1,
        51,
    );
    let settles = dock_settler(&mut runner, window_id, doomed, 1);

    runner.settle_widgets(window_id);

    let poked = reading(&runner, window_id, |ctx| ctx.read_all::<Poked>().count());
    assert_eq!(poked, 0, "the op applied");
    assert_eq!(settles.load(Ordering::SeqCst), 2, "and the window settled once more after it");
}

#[tokio::test]
async fn a_settle_that_never_stops_writing_is_given_up_on() {
    let (mut runner, _dispatched) = test_runner();
    let window_id = open_window(&mut runner);
    let settles = dock_settler(&mut runner, window_id, WidgetId::from_raw(4242), usize::MAX);

    runner.settle_widgets(window_id);

    assert_eq!(settles.load(Ordering::SeqCst), SETTLE_PASSES);
}

/// Types `x` into its buffer on its first settle.
struct Typist {
    buffer: SharedBuffer,
    typed: bool,
}

impl Renderable for Typist {
    type Mount = RenderOnly;

    fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
    fn settle(&mut self, _ctx: &mut CtxMut<'_, Of<Self>>) {
        if std::mem::replace(&mut self.typed, true) {
            return;
        }
        let mut buffer = self.buffer.write();
        let epoch = buffer.history().mutation_epoch();
        let changes = Transaction::change(buffer.rope(), [(0, 0, Some("x".into()))].into_iter());
        buffer.apply(changes.changes(), epoch, &LanguageRegistry::default()).expect("applies");
    }
}

#[tokio::test]
async fn an_edit_made_by_a_settle_is_announced_before_the_runner_waits() {
    let (mut runner, mut dispatched) = test_runner();
    let handle = memory_buffer(&runner, "hello");
    let typing = open_window_on(&mut runner, handle.clone());
    let following = open_window_on(&mut runner, handle.clone());
    let typist = Typist { buffer: runner.env.buffers().get_from_handle(&handle), typed: false };
    runner.windows.get_mut(&typing).expect("open").window.add_docked_widget_with_id(
        WidgetId::from_raw(9191),
        DockedEntry::RenderOnly(RenderOnlyEntry::new(typist)),
        DockPosition::Bottom,
        1,
        50,
    );
    runner.written_to.insert(typing);

    let repaint = runner.settle_written();

    let edits = announced::<BufferEdited>(&mut dispatched);
    assert_eq!(edits.iter().map(|edit| edit.buffer_id).collect::<Vec<_>>(), [handle.id()]);
    assert!(repaint.contains(&following), "the window following the edit is settled too");
    assert_eq!(cursor(&runner, following), 1);
}

/// Addressed to the window it names, and about nothing.
struct Knock;

impl Event for Knock {
    type Scope = InWindow;
    type Payload = ();
}

#[tokio::test]
async fn a_new_window_settles_for_its_first_frame_without_open_handlers() {
    let (mut runner, _dispatched) = test_runner();
    let client = Box::new(Unseen);
    let window_id = runner.handle_init(80, 24, client, ClientEnv::default(), None).expect("open");

    assert!(runner.settled.contains(&window_id));
    assert_eq!(runner.settle_written(), HashSet::from([window_id]));
}

#[tokio::test]
async fn a_window_opens_panes_with_the_environment_its_client_sent() {
    let multiplexer = Arc::new(RecordingMultiplexer::default());
    let env = engine::env_with_multiplexer(EditorConfig::default(), multiplexer.clone());
    let (_, writer) = engine::env_and_writer(EditorConfig::default());
    let (mut runner, _dispatched) = runner_on(env, writer.into_inner());
    let client_env = ClientEnv::from_iter([("REX_BLOCK", "block:1")]);
    let splash: SplashFactory =
        Arc::new(|| FocusEntry::new::<FloatingMode>(FloatingProbe { hits: Arc::default() }));

    for splash_factory in [None, Some(splash)] {
        runner.splash_factory = splash_factory;
        let window_id =
            runner.handle_init(80, 24, Box::new(Unseen), client_env.clone(), None).expect("open");
        let bus = runner.bus();
        let window = &runner.windows.get(&window_id).expect("open").window;
        CtxFactory::new(&runner.env, &bus, &runner.windows)
            .read(window, |ctx| Command::new("yazi").run_in_pane(ctx, LaunchMode::Float))
            .expect("pane opens");
    }

    let sent: Vec<_> = multiplexer.panes().into_iter().map(|pane| pane.client_env).collect();
    assert_eq!(sent, [client_env.clone(), client_env]);
}

#[tokio::test]
async fn an_addressed_event_nothing_takes_leaves_its_window_alone() {
    let (mut runner, _dispatched) = test_runner();
    let window_id = open_window(&mut runner);
    let settles = dock_settler(&mut runner, window_id, WidgetId::from_raw(4242), 0);

    let repaint = runner.deliver_addressed(window_id, &AnyEvent::new_in::<Knock>(window_id, ()));

    assert!(!repaint, "nothing to repaint");
    assert_eq!(settles.load(Ordering::SeqCst), 0, "and nothing settled");
}

#[tokio::test]
async fn a_redraw_repaints_a_window_and_settles_nothing() {
    let (mut runner, _dispatched) = test_runner();
    let window_id = open_window(&mut runner);
    let settles = dock_settler(&mut runner, window_id, WidgetId::from_raw(4242), 0);
    let (mut batch, mut repaint) = (VecDeque::new(), HashSet::new());

    let redraw = EngineMsg::Dispatch { message: DispatchMessage::Redraw };
    runner.handle_at(0, redraw, &mut batch, &mut repaint).await;

    assert!(repaint.contains(&window_id));
    assert_eq!(settles.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_window_settled_after_it_was_written_into_is_repainted_and_not_settled_again() {
    let (mut runner, _dispatched) = test_runner();
    let window_id = open_window(&mut runner);
    let settles = dock_settler(&mut runner, window_id, WidgetId::from_raw(4242), 0);
    let written = vec![(window_id, WindowOp::RemoveWidget { widget_id: WidgetId::from_raw(1) })];
    runner.apply_queued_ops(written).expect("applied");

    runner.settle_widgets(window_id);
    let repaint = runner.settle_written();

    assert_eq!(settles.load(Ordering::SeqCst), 1);
    assert!(repaint.contains(&window_id));
}

#[tokio::test]
async fn an_inline_key_binding_settles_its_window() {
    let (mut runner, _dispatched) = test_runner();
    let window_id = open_window(&mut runner);
    let settles = dock_settler(&mut runner, window_id, WidgetId::from_raw(4242), 0);
    let (bus, ran) = (runner.bus(), Arc::new(AtomicUsize::new(0)));

    runner.run_keybind(window_id, counting(&ran), &bus).expect("the binding runs");

    assert_eq!(settles.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_addressed_event_a_widget_takes_settles_and_repaints_its_window() {
    let (mut runner, _dispatched) = test_runner();
    let window_id = open_window(&mut runner);
    let listen = BindingInvocation::Inline(Arc::new(move |ctx| {
        let editor = ctx.main_widget().typed::<Editor>().expect("an editor").handle();
        ctx.on::<Knock>().target(editor).call(
            |_: &mut Editor, _: &(), _: &mut CtxMut<'_, Of<Editor>>| -> anyhow::Result<()> {
                Ok(())
            },
        );
        Ok(())
    }));
    let bus = runner.bus();
    runner.run_keybind(window_id, listen, &bus).expect("the listener registers");
    let settles = dock_settler(&mut runner, window_id, WidgetId::from_raw(4242), 0);

    let repaint = runner.deliver_addressed(window_id, &AnyEvent::new_in::<Knock>(window_id, ()));

    assert!(repaint, "repainted");
    assert_eq!(settles.load(Ordering::SeqCst), 1, "after settling");
}

#[tokio::test]
async fn a_widget_takes_an_event_once_its_editor_has_followed_the_text() {
    let (mut runner, _dispatched) = test_runner();
    let handle = memory_buffer(&runner, "hello");
    let window_id = open_window_on(&mut runner, handle.clone());
    let seen = Arc::new(AtomicUsize::new(usize::MAX));
    let saw = Arc::clone(&seen);
    let listen = BindingInvocation::Inline(Arc::new(move |ctx| {
        let saw = Arc::clone(&saw);
        let editor = ctx.main_widget().typed::<Editor>().expect("an editor").handle();
        ctx.on::<Knock>().target(editor).call(
            move |editor: &mut Editor,
                  _: &(),
                  _: &mut CtxMut<'_, Of<Editor>>|
                  -> anyhow::Result<()> {
                let text = editor.document().buffer().read().rope().clone();
                let cursor = editor.document().selection().primary().cursor(text.slice(..));
                saw.store(cursor, Ordering::SeqCst);
                Ok(())
            },
        );
        Ok(())
    }));
    let bus = runner.bus();
    runner.run_keybind(window_id, listen, &bus).expect("the listener registers");
    let before = cursor(&runner, window_id);
    // An edit no window made, as a plugin's handler for the same event makes one.
    buffer_edit(&runner, &handle, 0, 0, "ab");

    runner.deliver_addressed(window_id, &AnyEvent::new_in::<Knock>(window_id, ()));

    let after = cursor(&runner, window_id);
    assert_ne!(after, before, "the edit moved the cursor");
    assert_eq!(seen.load(Ordering::SeqCst), after, "and the widget saw it moved");
}

#[tokio::test]
async fn an_addressed_event_settles_and_repaints_a_window_already_written_into() {
    let (mut runner, _dispatched) = test_runner();
    let handle = memory_buffer(&runner, "hello");
    let window_id = open_window_on(&mut runner, handle.clone());
    let settles = dock_settler(&mut runner, window_id, WidgetId::from_raw(4242), 0);
    buffer_edit(&runner, &handle, 0, 0, "x");
    runner.follow_edits();

    let repaint = runner.deliver_addressed(window_id, &AnyEvent::new_in::<Knock>(window_id, ()));

    assert!(repaint, "repainted");
    assert_eq!(settles.load(Ordering::SeqCst), 1, "after settling");
}

#[tokio::test]
async fn an_edit_is_announced_before_anything_a_settle_against_it_fires() {
    let (mut runner, mut dispatched) = test_runner();
    let handle = memory_buffer(&runner, "hello");
    let window = open_window_on(&mut runner, handle.clone());
    runner.settle_widgets(window);
    while dispatched.try_recv().is_ok() {}
    let buffer = runner.env.buffers().get_from_handle(&handle);
    {
        let mut buffer = buffer.write();
        let change = Transaction::change(buffer.rope(), [(0, 0, Some("ab".into()))].into_iter());
        let epoch = buffer.history().mutation_epoch();
        let configured = runner.env.live_config().load();
        buffer.apply(change.changes(), epoch, configured.runtime.languages()).expect("applies");
    }

    runner.settle_widgets(window);

    let fired: Vec<TypeId> = std::iter::from_fn(|| dispatched.try_recv().ok())
        .filter_map(|msg| match msg {
            EngineMsg::Dispatch { message: DispatchMessage::Event(event) } => {
                Some(event.event_type())
            }
            _ => None,
        })
        .collect();
    let edited = fired.iter().position(|kind| *kind == TypeId::of::<BufferEdited>());
    let moved = fired.iter().position(|kind| *kind == TypeId::of::<SelectionChanged>());
    let in_order = matches!((edited, moved), (Some(edited), Some(moved)) if edited < moved);
    assert!(in_order, "the edit first: {fired:?}");
}

/// Draws nothing; something for a settle to remove.
struct Poked;

impl Renderable for Poked {
    type Mount = RenderOnly;

    fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
}

/// Formats by putting `z` on a line of its own before the text.
struct Prepend;

impl Plugin for Prepend {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.register_formatter("prepend");
        Ok(())
    }
}

impl Formatter for Prepend {
    fn format(&mut self, request: FormatRequest, reply: FormatReply, _: &mut CtxMut<'_, Global>) {
        let mut text = request.text;
        text.insert(0, "z\n");
        reply.formatted(text);
    }
}

#[tokio::test]
async fn a_format_on_save_is_written_then_runs_and_every_window_follows_it() {
    // The format waits on the real clock, so a slow machine must not time it out.
    let mut editor = EditorConfig::default();
    editor.format.timeout = Duration::from_secs(3600);
    let env = engine::env(editor);
    let mut catalogs = Catalogs::new();
    let mut actions = ActionRegistryBuilder::new();
    let mut keymaps = KeymapRegistry::default();
    let mut registry = Registry::default();
    let config = env.live_config().load().config.clone();
    let registrar =
        PluginRegistrar::new(&config, &mut actions, &mut keymaps, &mut catalogs, &mut registry);
    let plugin: Box<dyn RunnablePlugin> =
        Box::new(PluginWrapper::set_up(Prepend, registrar).expect("sets up"));
    let mut language = LanguageConfig::new("prepended");
    language.file_types = vec!["pre".into()];
    language.editor.format.formatter = Some("prepend".into());
    language.editor.format.on_save = Some(true);
    catalogs.catalog_mut::<LanguageConfig>().add(language).expect("added");
    let runtime = Arc::new(GlobalRuntime::new(&config.theme, catalogs).expect("runtime"));
    let (live_config, writer) = LiveConfig::new(Arc::clone(&config), Arc::clone(&runtime));
    let plugins = PluginRegistry::new(vec![plugin], &actions.finish(), &registry);
    let (tx, mut dispatched) = mpsc::unbounded_channel();
    let env = env.with_live_config(live_config);
    let mut runner = Runner::new(env, writer, plugins.expect("owned"), tx, None).unwrap();

    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("a.pre");
    fs::write(&path, "a\n").expect("written");
    let buffer = BufferBuilder::new()
        .from_file(path.clone())
        .with_languages(runtime.languages())
        .build()
        .expect("buffer");
    let handle = runner.env.buffers().insert(buffer);
    let saving = open_window_on(&mut runner, handle.clone());
    let following = open_window_on(&mut runner, handle.clone());
    let shared = runner.env.buffers().get_from_handle(&handle);
    let then = ActionInvocation::new(ActionId::new("test.then"), ParamsSource::Unit, None);
    let bus = runner.bus();
    let factory = CtxFactory::new(&runner.env, &bus, &runner.windows);
    let window = &runner.windows.get(&saving).expect("open").window;
    factory.in_window(window, |ctx| {
        save::request_save(&shared, Some(AfterSave::new(saving, then)), ctx);
    });

    let mut followed = None;
    for handled in 0.. {
        assert!(handled < 100, "the save's `then` arrives within 100 messages");
        let msg = tokio::time::timeout(Duration::from_secs(10), dispatched.recv())
            .await
            .expect("the save's `then` arrives in time")
            .expect("the runner holds a sender");
        let formatted = matches!(msg, EngineMsg::Dispatch { message: DispatchMessage::OnLoop(_) });
        match msg {
            EngineMsg::Dispatch { message: DispatchMessage::Action { invocation, .. } }
                if invocation.action() == ActionId::new("test.then") =>
            {
                break;
            }
            msg => runner.handle_message(msg, &mut VecDeque::new(), &mut HashSet::new()).await,
        }
        if formatted {
            followed = Some(cursor(&runner, following));
        }
    }

    assert_eq!(fs::read_to_string(&path).expect("read"), "z\na\n");
    assert_eq!(followed, Some(2), "on the `a` as soon as the format applies");
}

#[test]
fn a_window_that_could_not_be_made_names_each_cause_once() {
    let dir = tempfile::tempdir().expect("temp dir");
    let built =
        crate::buffer::core::BufferBuilder::new().from_file(dir.path().to_path_buf()).build();
    let Err(err) = snafu::ResultExt::context(built, BuildBufferSnafu) else {
        panic!("a directory is not a file");
    };

    assert_eq!(
        keydo_stdx::error::with_causes(&crate::engine::window_not_opened(err)),
        format!(
            "Could not open the window: Could not build the buffer: Could not open {:?}, which is \
             not a regular file",
            dir.path()
        )
    );
}

#[test]
fn a_file_that_could_not_be_read_names_why_once() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("locked.txt");
    std::fs::write(&path, "text").expect("written");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).expect("locked");
    if std::fs::read(&path).is_ok() {
        // Root reads the file anyway, so there is no failure to report.
        return;
    }
    let built = crate::buffer::core::BufferBuilder::new().from_file(path.clone()).build();
    let Err(err) = snafu::ResultExt::context(built, BuildBufferSnafu) else {
        panic!("a file nobody may read is not read");
    };

    let denied = std::io::Error::from_raw_os_error(13);
    assert_eq!(
        keydo_stdx::error::with_causes(&crate::engine::window_not_opened(err)),
        format!(
            "Could not open the window: Could not build the buffer: Could not read {path:?}: \
             {denied}"
        )
    );
}

#[derive(Debug, Default, clap::Parser, serde::Serialize, serde::Deserialize)]
struct GoArgs {
    line: u32,
}

struct GoPlugin;

impl Plugin for GoPlugin {
    type Requires = ();
}

struct Go;

impl Action for Go {
    const ID: &'static str = "test.runner.go";
    const TITLE: &'static str = "Go";
    const DESCRIPTION: &'static str = "Goes to a line.";
    const CATEGORY: &'static str = "test";
    type Params = crate::action::ClapParams<GoArgs>;
    type Target = crate::action::PluginTarget<GoPlugin>;
}

#[tokio::test]
async fn help_for_an_action_is_shown_as_information_and_not_refused() {
    let (mut runner, mut dispatched) = test_runner();
    let mut actions = engine::Actions::new();
    actions.register_plugin_action::<Go>().expect("registers");
    runner.env = reassembled(&runner.env, KeymapRegistry::new(), actions.finish());

    let request = ActionRequest::command_line("test.runner.go --help");
    runner.handle_action_request(WINDOW, request).await.expect("help is an answer");

    let shown = announced::<UserNotification>(&mut dispatched);
    let [notification] = shown.as_slice() else { panic!("shown once: {shown:?}") };
    assert_eq!(notification.level, NotificationLevel::Info, "{notification:?}");
    assert!(notification.message.starts_with("Usage: "), "{notification:?}");
}

#[tokio::test]
async fn arguments_that_do_not_parse_are_reported_once() {
    let (mut runner, mut dispatched) = test_runner();
    let mut actions = engine::Actions::new();
    actions.register_plugin_action::<Go>().expect("registers");
    runner.env = reassembled(&runner.env, KeymapRegistry::new(), actions.finish());

    let request = ActionRequest::command_line("test.runner.go nine");
    let rejected = runner.handle_action_request(WINDOW, request).await.expect_err("rejected");
    let rejected = keydo_stdx::error::with_causes(&rejected);

    let shown = announced::<UserNotification>(&mut dispatched);
    assert_eq!(shown, [Notification::error(rejected.clone())]);
    assert!(
        rejected.starts_with(
            "Could not parse the arguments to `test.runner.go`: error: invalid value 'nine' for \
             '<LINE>': invalid digit found in string"
        ),
        "{rejected}"
    );
}

mod input;
mod ordering;
