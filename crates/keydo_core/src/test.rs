//! Test helpers.
use std::cmp::Reverse;

use ropey::Rope;
use smallvec::SmallVec;
use unicode_segmentation::UnicodeSegmentation;

use crate::selection::Range;
use crate::selection::Selection;

/// Convert annotated test string to test string and selection.
///
/// `#[|` for primary selection with head before anchor followed by `]#`.
/// `#(|` for secondary selection with head before anchor followed by `)#`.
/// `#[` for primary selection with head after anchor followed by `|]#`.
/// `#(` for secondary selection with head after anchor followed by `|)#`.
///
/// If the selection contains any LF or CRLF sequences, which are immediately
/// followed by the same grapheme, then the subsequent one is removed. This is
/// to allow representing having the cursor over the end of the line.
///
/// # Examples
///
/// ```
/// use keydo_core::selection::Range;
/// use keydo_core::selection::Selection;
/// use keydo_core::test::print;
/// use smallvec::smallvec;
///
/// assert_eq!(
///     print("#[a|]#b#(|c)#"),
///     ("abc".to_owned(), Selection::new(smallvec![Range::new(0, 1), Range::new(3, 2)], 0))
/// );
/// ```
///
/// # Panics
///
/// Panics when missing primary or appeared more than once.
/// Panics when missing head or anchor.
/// Panics when head come after head or anchor come after anchor.
pub fn print(s: &str) -> (String, Selection) {
    let mut primary_idx = None;
    let mut ranges = SmallVec::new();
    let mut iter = UnicodeSegmentation::graphemes(s, true).peekable();
    let mut left = String::with_capacity(s.len());

    'outer: while let Some(c) = iter.next() {
        let start = left.chars().count();

        if c != "#" {
            left.push_str(c);
            continue;
        }

        let (is_primary, close_pair) = match iter.next() {
            Some("[") => (true, "]"),
            Some("(") => (false, ")"),
            Some(ch) => {
                left.push('#');
                left.push_str(ch);
                continue;
            }
            None => break,
        };

        if is_primary && primary_idx.is_some() {
            panic!("primary `#[` already appeared {:?} {:?}", left, s);
        }

        let head_at_beg = iter.next_if_eq(&"|").is_some();
        let last_grapheme =
            |s: &str| UnicodeSegmentation::graphemes(s, true).next_back().map(String::from);

        while let Some(c) = iter.next() {
            let next = iter.peek();
            let mut prev = last_grapheme(left.as_str());

            if !(c == close_pair && next == Some(&"#")) {
                left.push_str(c);
                continue;
            }

            if !head_at_beg {
                match &prev {
                    Some(p) if p != "|" => {
                        left.push_str(c);
                        continue;
                    }
                    Some(p) if p == "|" => {
                        left.pop().unwrap(); // pop the |
                        prev = last_grapheme(left.as_str());
                    }
                    _ => (),
                }
            }

            iter.next(); // skip "#"
            let next = iter.peek();

            // skip explicit line end inside selection
            if (prev == Some(String::from("\r\n")) || prev == Some(String::from("\n")))
                && next.map(|n| String::from(*n)) == prev
            {
                iter.next();
            }

            if is_primary {
                primary_idx = Some(ranges.len());
            }

            let (anchor, head) = match head_at_beg {
                true => (left.chars().count(), start),
                false => (start, left.chars().count()),
            };

            ranges.push(Range::new(anchor, head));
            continue 'outer;
        }

        if head_at_beg {
            panic!("missing end `{}#` {:?} {:?}", close_pair, left, s);
        } else {
            panic!("missing end `|{}#` {:?} {:?}", close_pair, left, s);
        }
    }

    let primary = match primary_idx {
        Some(i) => i,
        None => panic!("missing primary `#[|]#` {:?}", s),
    };

    let selection = Selection::new(ranges, primary);
    (left, selection)
}

/// Convert test string and selection to annotated test string.
///
/// `#[|` for primary selection with head before anchor followed by `]#`.
/// `#(|` for secondary selection with head before anchor followed by `)#`.
/// `#[` for primary selection with head after anchor followed by `|]#`.
/// `#(` for secondary selection with head after anchor followed by `|)#`.
///
/// # Examples
///
/// ```
/// use keydo_core::selection::Range;
/// use keydo_core::selection::Selection;
/// use keydo_core::test::plain;
/// use smallvec::smallvec;
///
/// assert_eq!(
///     plain("abc", &Selection::new(smallvec![Range::new(0, 1), Range::new(3, 2)], 0)),
///     "#[a|]#b#(|c)#".to_owned()
/// );
/// ```
pub fn plain<R: Into<Rope>>(s: R, selection: &Selection) -> String {
    let s = s.into();
    let primary = selection.primary_index();
    let mut out = String::with_capacity(s.len_bytes() + 5 * selection.len());
    out.push_str(&s.to_string());

    let mut insertion: Vec<_> = selection
        .iter()
        .enumerate()
        .flat_map(|(i, range)| {
            // sort like this before reversed so anchor < head later
            match (range.anchor < range.head, i == primary) {
                (true, true) => [(range.anchor, "#["), (range.head, "|]#")],
                (true, false) => [(range.anchor, "#("), (range.head, "|)#")],
                (false, true) => [(range.anchor, "]#"), (range.head, "#[|")],
                (false, false) => [(range.anchor, ")#"), (range.head, "#(|")],
            }
        })
        .map(|(char_idx, marker)| (s.char_to_byte(char_idx), marker))
        .collect();

    // insert in reverse order
    insertion.sort_unstable_by_key(|k| Reverse(k.0));
    for (i, s) in insertion {
        out.insert_str(i, s);
    }
    out
}

/// A runtime, and a window over one buffer, for tests in keydo_core and in plugins to drive.
#[cfg(any(test, feature = "test-support"))]
pub mod runtime {
    use std::any::TypeId;
    use std::mem;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::OnceLock;

    use parking_lot::Mutex;
    use ratatui::buffer::Buffer as Cells;
    use ropey::Rope;

    use crate::action::ActionInvocation;
    use crate::action::ActionRegistry;
    use crate::action::ActionRegistryBuilder;
    use crate::attachment::Attachment;
    use crate::attachment::AttachmentFlow;
    use crate::buffer::core::Buffer;
    use crate::buffer::core::BufferSource;
    use crate::buffer::events::BufferEdit;
    use crate::buffer::events::ClosedBuffer;
    use crate::buffer::events::EditedBuffer;
    use crate::buffer::events::ModifiedChange;
    use crate::buffer::events::ModifiedChanged;
    use crate::buffer::events::RetargetedBuffer;
    use crate::buffer::store::BufferHandle;
    use crate::config::EditorConfig;
    use crate::config::GlobalConfig;
    use crate::config::ThemeConfig;
    use crate::context::ExecutionContext;
    use crate::context::ExecutionContextFactory;
    use crate::context::ExecutionContextInner;
    use crate::context::RuntimeEnv;
    use crate::context::WindowLookup;
    use crate::dispatch::Delayed;
    use crate::dispatch::DispatchBus;
    use crate::dispatch::DispatchMessage;
    use crate::dispatch::DispatchSink;
    use crate::event::Event;
    use crate::event::KeydoEvent;
    use crate::extensions::GlobalExtensions;
    use crate::input::TextIntent;
    use crate::keymap::KeymapRegistry;
    use crate::keymap::default_leader_sequence;
    use crate::live_config::LiveConfig;
    use crate::live_config::LiveConfigWriter;
    use crate::multiplexer::CommandTemplate;
    use crate::multiplexer::MultiplexerConfig;
    use crate::plugin::Plugin;
    use crate::plugin::PluginRegistrar;
    use crate::plugin::PluginWrapper;
    use crate::plugin::RunnablePlugin;
    use crate::runtime::GlobalRuntime;
    use crate::server::LoggingInfo;
    use crate::server::ServerSnapshot;
    use crate::settings::SettingChange;
    use crate::theme::BASE16_DEFAULT;
    use crate::tui::widget::Focusable;
    use crate::tui::widget::ViewContext;
    use crate::tui::widget::ViewEnv;
    use crate::tui::widget::WidgetId;
    use crate::tui::widget::editor::Editor;
    use crate::tui::widget::editor::NoopEditorMovementFactory;
    use crate::tui::widget::editor::movement::EditorView;
    use crate::watch::FileWatcher;
    use crate::window::CursorRenderInfo;
    use crate::window::FocusId;
    use crate::window::SETTLE_PASSES;
    use crate::window::Window;
    use crate::window::WindowId;
    use crate::window::WindowOp;
    use crate::workspace::WorkspaceCache;

    /// A runtime with no plugins, on keydo's own languages and theme, built once per process.
    pub fn env(editor: EditorConfig) -> RuntimeEnv {
        env_and_writer(editor).0
    }

    fn config(editor: EditorConfig) -> Arc<GlobalConfig> {
        let multiplexer = MultiplexerConfig::new(
            CommandTemplate { program: "true", args: &["{script}"] },
            CommandTemplate { program: "true", args: &["{script}"] },
        )
        .expect("test multiplexer config");
        Arc::new(GlobalConfig {
            editor_movement: Arc::new(NoopEditorMovementFactory),
            editor,
            leader: default_leader_sequence(),
            multiplexer,
            theme: ThemeConfig::new(BASE16_DEFAULT),
        })
    }

    /// Runs `read` with the view of an empty window configured with `editor`, for a document
    /// laid out on its own.
    pub fn viewing<R>(editor: EditorConfig, read: impl FnOnce(&ViewContext<'_>) -> R) -> R {
        let buffer = Buffer::from_rope_with_source(
            BufferSource::Memory { name: "viewing".into() },
            Rope::new(),
            None,
        );
        Stage::new(env(editor), buffer, Arc::new(NoopDispatchSink)).view(read)
    }

    /// [`env`], and the writer that changes its config, as the runner holds it.
    pub fn env_and_writer(editor: EditorConfig) -> (RuntimeEnv, LiveConfigWriter) {
        static RUNTIME: OnceLock<Arc<GlobalRuntime>> = OnceLock::new();
        let config = config(editor);
        let runtime = RUNTIME.get_or_init(|| Arc::new(GlobalRuntime::built_in().expect("runtime")));
        let (live_config, writer) = LiveConfig::new(config, Arc::clone(runtime));
        let env = RuntimeEnv {
            buffers: Arc::default(),
            live_config,
            actions: Arc::new(widget_actions()),
            keymaps: Arc::new(KeymapRegistry::default()),
            gutters: Arc::default(),
            decorations: Arc::default(),
            layouts: Arc::default(),
            globals: GlobalExtensions::new(),
            server_snapshot: ServerSnapshot::new(
                0,
                LoggingInfo::new(PathBuf::new(), String::new()),
            ),
            watcher: FileWatcher::new().expect("file watcher"),
        };
        (env, writer)
    }

    pub struct NoopDispatchSink;

    impl DispatchSink for NoopDispatchSink {
        fn dispatch(&self, _message: DispatchMessage) {}
    }

    /// Keeps what is dispatched to it, in order, for a test to read back.
    #[derive(Default)]
    pub struct Recorder {
        events: Mutex<Vec<Event>>,
        actions: Mutex<Vec<ActionInvocation>>,
        configures: Mutex<Vec<SettingChange>>,
        later: Mutex<Vec<Delayed>>,
    }

    impl Recorder {
        /// The events dispatched since last asked, oldest first.
        pub fn take(&self) -> Vec<Event> {
            mem::take(&mut self.events.lock())
        }

        /// The actions dispatched to windows since last asked, oldest first.
        pub fn take_actions(&self) -> Vec<ActionInvocation> {
            mem::take(&mut self.actions.lock())
        }

        /// The setting changes dispatched since last asked, oldest first.
        pub fn take_configures(&self) -> Vec<SettingChange> {
            mem::take(&mut self.configures.lock())
        }

        /// The timers armed since last asked, oldest first, for a test to count or fire.
        pub fn take_later(&self) -> Vec<Delayed> {
            mem::take(&mut self.later.lock())
        }
    }

    impl DispatchSink for Recorder {
        fn dispatch(&self, message: DispatchMessage) {
            match message {
                DispatchMessage::Event(event) => self.events.lock().push(event),
                DispatchMessage::Action { invocation, .. } => self.actions.lock().push(invocation),
                DispatchMessage::Configure(change) => self.configures.lock().push(change),
                DispatchMessage::Later(delayed) => self.later.lock().push(delayed),
                DispatchMessage::ServerAction { .. } | DispatchMessage::Redraw => {}
            }
        }
    }

    /// Holds each timer's event until [`Self::fire`], and passes everything else to `inner`.
    pub struct Timers {
        inner: Arc<dyn DispatchSink>,
        pending: Mutex<Vec<Delayed>>,
    }

    impl Timers {
        pub fn new(inner: Arc<dyn DispatchSink>) -> Self {
            Self { inner, pending: Mutex::default() }
        }

        /// Takes every timer armed by now, soonest due first.
        ///
        /// Timers due together come in the order they were armed. That order is this fake's;
        /// the runner promises none for them.
        pub fn take(&self) -> Vec<Delayed> {
            let mut armed = mem::take(&mut *self.pending.lock());
            armed.sort_by_key(Delayed::due);
            armed
        }

        /// Sends `inner` the event of every timer armed by now and not cancelled, in the order
        /// [`Self::take`] gives, without waiting for any; returns how many it sent.
        pub fn fire(&self) -> usize {
            let mut fired = 0;
            for event in self.take().into_iter().filter_map(Delayed::into_event) {
                self.inner.dispatch(DispatchMessage::Event(event));
                fired += 1;
            }
            fired
        }
    }

    impl DispatchSink for Timers {
        fn dispatch(&self, message: DispatchMessage) {
            match message {
                DispatchMessage::Later(delayed) => self.pending.lock().push(delayed),
                message => self.inner.dispatch(message),
            }
        }
    }

    /// The widget actions the binary declares, registered as the editor registers them.
    fn widget_actions() -> ActionRegistry {
        let mut actions = ActionRegistryBuilder::new();
        actions.register_inventory_widget_actions().expect("the widget actions register");
        actions.finish().expect("an action registry")
    }

    /// The stage's window, for a handler run with no window of its own.
    struct Only<'a>(&'a Window);

    impl WindowLookup for Only<'_> {
        fn window(&self, window_id: WindowId) -> Option<&Window> {
            (self.0.id == window_id).then_some(self.0)
        }
    }

    /// The runtime holds no window but the stage's own.
    struct NoOtherWindows;

    impl WindowLookup for NoOtherWindows {
        fn window(&self, _window_id: WindowId) -> Option<&Window> {
            None
        }
    }

    /// A plugin set up the way the editor sets it up, its events handed to what it registered.
    pub struct Plugged<P: Plugin> {
        wrapper: PluginWrapper<P>,
    }

    impl<P: Plugin> Plugged<P> {
        pub fn new(plugin: P, env: &RuntimeEnv) -> Self {
            let mut actions = ActionRegistryBuilder::new();
            actions.register_inventory_widget_actions().expect("the widget actions register");
            let mut keymaps = KeymapRegistry::default();
            let configured = env.live_config.load();
            let registrar = PluginRegistrar::<P>::new(
                configured.config.as_ref(),
                &mut actions,
                &mut keymaps,
                Arc::clone(&env.gutters),
                Arc::clone(&env.decorations),
                Arc::clone(&env.layouts),
            );
            let wrapper = PluginWrapper::set_up(plugin, registrar).expect("the plugin sets up");
            Self { wrapper }
        }

        pub fn plugin(&mut self) -> &mut P {
            &mut self.wrapper.instance
        }
    }

    /// One window over one buffer, driven the way the runner drives it.
    pub struct Stage {
        env: RuntimeEnv,
        window: Window,
        buffer: BufferHandle,
        dispatch: DispatchBus,
        timers: Arc<Timers>,
        workspace: WorkspaceCache,
        /// Edits followed but not yet announced or taken by [`Stage::edits`].
        unannounced: Vec<BufferEdit>,
    }

    impl Stage {
        /// An 80 by 24 window showing `buffer`, its dispatches handed to `sink` but for its
        /// timers, which [`Self::fire_timers`] fires.
        pub fn new(env: RuntimeEnv, buffer: Buffer, sink: Arc<dyn DispatchSink>) -> Self {
            let timers = Arc::new(Timers::new(sink));
            let sink: Arc<dyn DispatchSink> = timers.clone();
            let buffer = env.buffers.insert(buffer);
            let shown = env.buffers.get_from_handle(&buffer);
            let window = Window::new_with_active_buffer(
                80,
                24,
                shown,
                buffer.clone(),
                Arc::clone(&sink),
                None,
                None,
                &env,
            );
            Self {
                env,
                window,
                buffer,
                dispatch: DispatchBus::new(sink),
                timers,
                workspace: WorkspaceCache::rooted_at(std::env::temp_dir()),
                unannounced: Vec::new(),
            }
        }

        /// The stage with `cwd` as where a handler with no file is rooted; a temp dir otherwise.
        pub fn rooted_at(mut self, cwd: impl Into<PathBuf>) -> Self {
            self.workspace = WorkspaceCache::rooted_at(cwd.into());
            self
        }

        pub fn env(&self) -> &RuntimeEnv {
            &self.env
        }

        pub fn window(&self) -> &Window {
            &self.window
        }

        /// The window itself, for a test that mounts widgets by hand.
        #[cfg(test)]
        pub(crate) fn window_mut(&mut self) -> &mut Window {
            &mut self.window
        }

        /// Resizes the window as a terminal resize does, then settles.
        pub fn resize(&mut self, width: u16, height: u16) {
            (self.window.width, self.window.height) = (width, height);
            self.settle();
        }

        pub fn buffer(&self) -> &BufferHandle {
            &self.buffer
        }

        /// Runs `handler` for the window, then applies, settles and flushes as the runner does.
        pub fn handle<R>(&mut self, handler: impl FnOnce(&mut dyn ExecutionContext) -> R) -> R {
            let (result, ops) = {
                let factory =
                    ExecutionContextFactory::new(&self.env, &self.dispatch, &NoOtherWindows);
                let workspace =
                    self.workspace.snapshot(self.window.active_buffer_id, &self.env.buffers);
                factory.with_window(&self.window, &workspace, |ctx| handler(ctx))
            };
            self.apply(ops);
            self.settle();
            self.flush();
            result
        }

        /// Runs `run` on widget `widget_id` as a widget action runs; `None` if it is gone.
        pub fn act_on<R>(
            &mut self,
            widget_id: WidgetId,
            run: impl FnOnce(&mut dyn Focusable, &mut dyn ExecutionContext) -> R,
        ) -> Option<R> {
            let (result, ops) = {
                let factory =
                    ExecutionContextFactory::new(&self.env, &self.dispatch, &NoOtherWindows);
                let workspace =
                    self.workspace.snapshot(self.window.active_buffer_id, &self.env.buffers);
                factory.with_focus_widget(
                    &mut self.window,
                    widget_id,
                    &workspace,
                    |widget, ctx| run(widget, ctx),
                )?
            };
            self.apply(ops);
            self.settle();
            self.flush();
            Some(result)
        }

        /// Runs `run` on widget `widget_id`'s newest `A` and the widget, as an attachment action
        /// runs; `false` if either is gone.
        pub fn act_attached<A: Attachment>(
            &mut self,
            widget_id: WidgetId,
            run: impl FnOnce(&mut A, &mut A::Widget, &mut dyn ExecutionContext) -> AttachmentFlow,
        ) -> bool {
            let attachment_type = TypeId::of::<A>();
            let Some(id) =
                self.window.newest_live_attachment(FocusId::new(widget_id), attachment_type)
            else {
                return false;
            };
            let (result, ops) = {
                let factory =
                    ExecutionContextFactory::new(&self.env, &self.dispatch, &NoOtherWindows);
                let workspace =
                    self.workspace.snapshot(self.window.active_buffer_id, &self.env.buffers);
                let dispatched = factory.with_attachment(
                    &mut self.window,
                    id,
                    attachment_type,
                    &workspace,
                    |attachment, widget, ctx| {
                        let attachment = attachment.downcast_mut::<A>().expect("an `A`");
                        let widget = widget.as_any_mut().downcast_mut().expect("its widget");
                        Ok(run(attachment, widget, ctx))
                    },
                );
                let Some(dispatched) = dispatched else { return false };
                dispatched
            };
            self.apply(ops);
            self.settle();
            self.flush();
            result.is_ok()
        }

        /// Runs `handler` with no current window, as an event addressed to no window runs.
        pub fn handle_windowless<R>(
            &mut self,
            handler: impl FnOnce(&mut dyn ExecutionContext) -> R,
        ) -> R {
            let (result, ops) = {
                let workspace = self.workspace.snapshot(None, &self.env.buffers);
                let lookup = Only(&self.window);
                let mut ctx = ExecutionContextInner::new_windowless(
                    &self.env,
                    &self.dispatch,
                    &workspace,
                    &lookup,
                );
                let result = handler(&mut ctx);
                (result, ctx.into_ops())
            };
            self.apply(ops);
            self.settle();
            self.flush();
            result
        }

        /// Runs `handler` on the focused widget as a widget action runs, then applies, settles and
        /// flushes as the runner does.
        pub fn act<W: Focusable, R>(
            &mut self,
            handler: impl FnOnce(&mut W, WidgetId, &mut dyn ExecutionContext) -> R,
        ) -> R {
            let widget_id = self.window.focused_widget().id.widget_id();
            let (result, ops) = {
                let factory =
                    ExecutionContextFactory::new(&self.env, &self.dispatch, &NoOtherWindows);
                let workspace =
                    self.workspace.snapshot(self.window.active_buffer_id, &self.env.buffers);
                factory
                    .with_focus_widget(&mut self.window, widget_id, &workspace, |widget, ctx| {
                        let widget = widget.as_any_mut().downcast_mut::<W>().expect("a focused W");
                        handler(widget, widget_id, ctx)
                    })
                    .expect("a focusable widget in focus")
            };
            self.apply(ops);
            self.settle();
            self.flush();
            result
        }

        /// The bus a handler on the stage is given, for what the test builds outside one.
        pub fn dispatch(&self) -> &DispatchBus {
            &self.dispatch
        }

        /// Hands the window's widgets, as [`Self::tell`] does, the event of every timer armed by
        /// now that is not cancelled when its turn comes, in the order [`Timers::take`] gives;
        /// returns how many it handed over.
        pub fn fire_timers(&mut self) -> usize {
            let mut fired = 0;
            for delayed in self.timers.take() {
                if let Some(event) = delayed.into_event() {
                    self.tell_event(&event);
                    fired += 1;
                }
            }
            fired
        }

        /// Hands the window's widgets an `E` as the runner does; `true` when one of them took it.
        pub fn tell<E: KeydoEvent>(&mut self, payload: E::Payload) -> bool {
            self.tell_event(&Event::new::<E>(payload))
        }

        fn tell_event(&mut self, event: &Event) -> bool {
            let (heard, ops) = {
                let workspace =
                    self.workspace.snapshot(self.window.active_buffer_id, &self.env.buffers);
                self.window.dispatch_widget_event(
                    event,
                    &self.env,
                    &self.dispatch,
                    &workspace,
                    &NoOtherWindows,
                )
            };
            self.apply(ops);
            self.settle();
            self.flush();
            heard.expect("the widgets handle the event")
        }

        /// Hands `payload` to `plugged`'s handlers for `E`, as [`Self::deliver_event`] does.
        pub fn deliver<E: KeydoEvent, P: Plugin>(
            &mut self,
            plugged: &mut Plugged<P>,
            payload: E::Payload,
        ) {
            self.deliver_event(plugged, Event::new::<E>(payload));
        }

        /// Hands `event` to `plugged`'s handlers for it, in the window it is addressed to or none.
        pub fn deliver_event<P: Plugin>(&mut self, plugged: &mut Plugged<P>, event: Event) {
            let run = |ctx: &mut dyn ExecutionContext| {
                plugged
                    .wrapper
                    .handle_event(event.event_type, &*event.payload, ctx)
                    .expect("the plugin handles the event");
            };
            match event.addressed_to() {
                Some(_) => self.handle(run),
                None => self.handle_windowless(run),
            }
        }

        /// Types `text` into the editor; see [`Self::input`].
        pub fn type_text(&mut self, text: &str) {
            self.input(TextIntent::Insert(text.into()));
        }

        /// Hands the editor `intent` as a movement would, then settles.
        pub fn input(&mut self, intent: TextIntent) {
            let mode = self.window.focused_widget().mode;
            let id = self.window.main_widget_info().id.widget_id();
            let configured = self.env.live_config.load();
            let editor = self
                .window
                .widget_any_mut(id)
                .and_then(|widget| widget.downcast_mut::<Editor>())
                .expect("the window shows an editor");
            let edit = {
                let buffer = editor.document.buffer.read();
                let selection = editor.document.selection();
                let view = EditorView {
                    rope: &buffer.rope,
                    selection,
                    line_ending: buffer.line_ending,
                    epoch: buffer.history.mutation_epoch(),
                    mode,
                    replaces_selection: editor.replaces_selection(),
                };
                let config = view.insert_config(&configured.config.editor);
                let Some(typed) = intent.to_transaction(&buffer.rope, selection, config) else {
                    return;
                };
                view.prepare(typed, &intent)
            };
            assert!(
                editor.apply_input(&edit, &configured.runtime),
                "the editor takes what is typed"
            );
            self.settle();
        }

        /// Announces the buffers' edits, then settles the window until its settles queue nothing.
        pub fn settle(&mut self) {
            for _ in 0..SETTLE_PASSES {
                self.announce_edits();
                let ops = {
                    let factory =
                        ExecutionContextFactory::new(&self.env, &self.dispatch, &NoOtherWindows);
                    let workspace =
                        self.workspace.snapshot(self.window.active_buffer_id, &self.env.buffers);
                    self.window.settle_widgets(&factory, &workspace)
                };
                if ops.is_empty() {
                    return;
                }
                self.apply(ops);
            }
            tracing::warn!("settles still writing after {SETTLE_PASSES} passes");
        }

        /// Takes the edits followed but not yet announced.
        pub fn edits(&mut self) -> Vec<BufferEdit> {
            self.follow_edits();
            mem::take(&mut self.unannounced)
        }

        /// Runs `read` with what a frame of the window is laid out and drawn with.
        pub fn view<R>(&mut self, read: impl FnOnce(&ViewContext<'_>) -> R) -> R {
            let workspace =
                self.workspace.snapshot(self.window.active_buffer_id, &self.env.buffers);
            let view = ViewEnv::new(&self.env, &workspace);
            read(&ViewContext::new(&view, &self.window))
        }

        /// Draws the window as the runner does, returning its cells and where its cursor is.
        pub fn draw_cells(&mut self) -> (Cells, Option<CursorRenderInfo>) {
            let workspace =
                self.workspace.snapshot(self.window.active_buffer_id, &self.env.buffers);
            let view = ViewEnv::new(&self.env, &workspace);
            let mut cells = Cells::empty(self.window.full());
            let cursor = self.window.draw(&view, &mut cells).cursor().cloned();
            (cells, cursor)
        }

        /// Draws the window, one string per row with its trailing blanks trimmed.
        pub fn draw(&mut self) -> Vec<String> {
            let (cells, _) = self.draw_cells();
            let area = cells.area;
            (0..area.height)
                .map(|y| {
                    let row: String = (0..area.width).map(|x| cells[(x, y)].symbol()).collect();
                    row.trim_end().to_string()
                })
                .collect()
        }

        /// Announces what the buffers have done, as the runner does after each unit of work.
        fn flush(&mut self) {
            self.announce_edits();
            for buffer in self.env.buffers.values() {
                let mut buffer = buffer.write();
                if let Some(modified) = buffer.take_modified_change() {
                    let change = ModifiedChange { buffer_id: buffer.id, modified };
                    self.dispatch.dispatch_event::<ModifiedChanged>(change);
                }
            }
            for retarget in self.env.buffers.take_retargeted() {
                self.dispatch.dispatch_event::<RetargetedBuffer>(retarget);
            }
            for buffer_id in self.env.buffers.take_closed() {
                self.dispatch.dispatch_event::<ClosedBuffer>(buffer_id);
            }
        }

        fn announce_edits(&mut self) {
            self.follow_edits();
            for edit in self.unannounced.drain(..) {
                self.dispatch.dispatch_event::<EditedBuffer>(edit);
            }
        }

        fn follow_edits(&mut self) {
            for buffer in self.env.buffers.values() {
                let edits = buffer.write().take_pending_edits();
                for edit in &edits {
                    self.window.follow_edit(edit);
                }
                self.unannounced.extend(edits);
            }
        }

        fn apply(&mut self, ops: Vec<(WindowId, WindowOp)>) {
            let id = self.window.id;
            let ops = ops.into_iter().filter(|(window, _)| *window == id).map(|(_, op)| op);
            if let Err(err) = self.window.apply_window_ops(ops.collect(), &self.env, &self.dispatch)
            {
                tracing::error!("window op failed: {err}");
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use ropey::Rope;

        use super::*;
        use crate::buffer::core::BufferSource;
        use crate::selection::Selection;
        use crate::transaction::Transaction;
        use crate::tui::widget::editor::Editor;

        #[test]
        fn a_settle_follows_an_edit_no_window_made_before_the_widgets_settle() {
            let buffer = Buffer::from_rope_with_source(
                BufferSource::Memory { name: "stage".into() },
                Rope::from_str("abc\n"),
                None,
            );
            let recorder = Arc::new(Recorder::default());
            let mut stage = Stage::new(env(EditorConfig::default()), buffer, recorder.clone());
            let text = stage.env().buffers.get_from_handle(stage.buffer());
            {
                let mut text = text.write();
                let change =
                    Transaction::change(&text.rope, [(0, 0, Some("xx".into()))].into_iter());
                let epoch = text.history.mutation_epoch();
                let configured = stage.env().live_config.load();
                let loader = configured.runtime.syntax_loader();
                text.apply(change.changes(), epoch, loader).expect("applies");
            }

            stage.settle();

            let selection = stage.handle(|ctx| {
                let window = ctx.current_window().expect("a window");
                window.main_ref::<Editor>().map(|editor| editor.document.selection().clone())
            });
            assert_eq!(selection, Some(Selection::point(2)), "moved past the text put before it");
            let announced =
                recorder.take().iter().filter(|event| event.payload.is::<BufferEdit>()).count();
            assert_eq!(announced, 1, "and announced as the runner announces it");
        }
    }
}

#[cfg(test)]
#[allow(clippy::module_inception)]
mod test {
    use super::*;

    #[test]
    fn print_single() {
        assert_eq!((String::from("hello"), Selection::single(1, 0)), print("#[|h]#ello"));
        assert_eq!((String::from("hello"), Selection::single(0, 1)), print("#[h|]#ello"));
        assert_eq!((String::from("hello"), Selection::single(4, 0)), print("#[|hell]#o"));
        assert_eq!((String::from("hello"), Selection::single(0, 4)), print("#[hell|]#o"));
        assert_eq!((String::from("hello"), Selection::single(5, 0)), print("#[|hello]#"));
        assert_eq!((String::from("hello"), Selection::single(0, 5)), print("#[hello|]#"));
    }

    #[test]
    fn print_multi() {
        assert_eq!(
            (
                String::from("hello"),
                Selection::new(SmallVec::from_slice(&[Range::new(1, 0), Range::new(5, 4)]), 0)
            ),
            print("#[|h]#ell#(|o)#")
        );
        assert_eq!(
            (
                String::from("hello"),
                Selection::new(SmallVec::from_slice(&[Range::new(0, 1), Range::new(4, 5)]), 0)
            ),
            print("#[h|]#ell#(o|)#")
        );
        assert_eq!(
            (
                String::from("hello"),
                Selection::new(SmallVec::from_slice(&[Range::new(2, 0), Range::new(5, 3)]), 0)
            ),
            print("#[|he]#l#(|lo)#")
        );
        assert_eq!(
            (
                String::from("hello\r\nhello\r\nhello\r\n"),
                Selection::new(
                    SmallVec::from_slice(&[
                        Range::new(7, 5),
                        Range::new(21, 19),
                        Range::new(14, 12)
                    ]),
                    0
                )
            ),
            print("hello#[|\r\n]#hello#(|\r\n)#hello#(|\r\n)#")
        );
    }

    #[test]
    fn print_multi_byte_code_point() {
        assert_eq!((String::from("„“"), Selection::single(1, 0)), print("#[|„]#“"));
        assert_eq!((String::from("„“"), Selection::single(2, 1)), print("„#[|“]#"));
        assert_eq!((String::from("„“"), Selection::single(0, 1)), print("#[„|]#“"));
        assert_eq!((String::from("„“"), Selection::single(1, 2)), print("„#[“|]#"));
        assert_eq!(
            (String::from("they said „hello“"), Selection::single(11, 10)),
            print("they said #[|„]#hello“")
        );
    }

    #[test]
    fn print_multi_code_point_grapheme() {
        assert_eq!(
            (String::from("hello 👨‍👩‍👧‍👦 goodbye"), Selection::single(13, 6)),
            print("hello #[|👨‍👩‍👧‍👦]# goodbye")
        );
    }

    #[test]
    fn plain_single() {
        assert_eq!("#[|h]#ello", plain("hello", &Selection::single(1, 0)));
        assert_eq!("#[h|]#ello", plain("hello", &Selection::single(0, 1)));
        assert_eq!("#[|hell]#o", plain("hello", &Selection::single(4, 0)));
        assert_eq!("#[hell|]#o", plain("hello", &Selection::single(0, 4)));
        assert_eq!("#[|hello]#", plain("hello", &Selection::single(5, 0)));
        assert_eq!("#[hello|]#", plain("hello", &Selection::single(0, 5)));
    }

    #[test]
    fn plain_multi() {
        assert_eq!(
            plain(
                "hello",
                &Selection::new(SmallVec::from_slice(&[Range::new(1, 0), Range::new(5, 4)]), 0)
            ),
            String::from("#[|h]#ell#(|o)#")
        );
        assert_eq!(
            plain(
                "hello",
                &Selection::new(SmallVec::from_slice(&[Range::new(0, 1), Range::new(4, 5)]), 0)
            ),
            String::from("#[h|]#ell#(o|)#")
        );
        assert_eq!(
            plain(
                "hello",
                &Selection::new(SmallVec::from_slice(&[Range::new(2, 0), Range::new(5, 3)]), 0)
            ),
            String::from("#[|he]#l#(|lo)#")
        );
        assert_eq!(
            plain(
                "hello\r\nhello\r\nhello\r\n",
                &Selection::new(
                    SmallVec::from_slice(&[
                        Range::new(7, 5),
                        Range::new(21, 19),
                        Range::new(14, 12)
                    ]),
                    0
                )
            ),
            String::from("hello#[|\r\n]#hello#(|\r\n)#hello#(|\r\n)#")
        );
    }

    #[test]
    fn plain_multi_byte_code_point() {
        assert_eq!(plain("„“", &Selection::single(1, 0)), String::from("#[|„]#“"));
        assert_eq!(plain("„“", &Selection::single(2, 1)), String::from("„#[|“]#"));
        assert_eq!(plain("„“", &Selection::single(0, 1)), String::from("#[„|]#“"));
        assert_eq!(plain("„“", &Selection::single(1, 2)), String::from("„#[“|]#"));
        assert_eq!(
            plain("they said „hello“", &Selection::single(11, 10)),
            String::from("they said #[|„]#hello“")
        );
    }

    #[test]
    fn plain_multi_code_point_grapheme() {
        assert_eq!(
            plain("hello 👨‍👩‍👧‍👦 goodbye", &Selection::single(13, 6)),
            String::from("hello #[|👨‍👩‍👧‍👦]# goodbye")
        );
    }
}
