//! Test helpers.
use std::cmp::Reverse;

use ropey::Rope;
use smallvec::SmallVec;
use unicode_segmentation::UnicodeSegmentation;

use crate::selection::Range;
use crate::selection::Selection;

/// Says a test is skipped because `what`'s grammar isn't built, or fails it when
/// `KEYDO_REQUIRE_GRAMMARS` is set, so a run that means to test with grammars cannot skip.
pub fn skip_without_grammar(what: &str) {
    assert!(
        std::env::var_os("KEYDO_REQUIRE_GRAMMARS").is_none(),
        "the {what} grammar isn't built, and KEYDO_REQUIRE_GRAMMARS is set"
    );
    eprintln!("skipping: the {what} grammar isn't built; `kdc --grammar --build` builds it");
}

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

/// An engine environment, and a window over one buffer, for tests in keydo_core and in plugins to
/// drive.
#[cfg(any(test, feature = "test-support"))]
pub mod engine {
    use std::any::TypeId;
    use std::mem;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::OnceLock;

    use crossterm::event::Event as CrosstermEvent;
    use keydo_types::BufferId;
    use keydo_types::ClientEnv;
    use keydo_types::ServerId;
    use keydo_types::WindowId;
    use parking_lot::Mutex;
    use ratatui::buffer::Buffer as Cells;
    use ropey::Rope;

    use crate::action::Action;
    use crate::action::ActionId;
    use crate::action::PluginTargetOf;
    use crate::action::alias::Alias;
    use crate::action::invocation::ActionInvocation;
    use crate::action::registry::ActionKind;
    use crate::action::registry::ActionRegistry;
    use crate::action::registry::ActionRegistryBuilder;
    use crate::attachment::Attachment;
    use crate::attachment::AttachmentFlow;
    use crate::buffer::core::Buffer;
    use crate::buffer::core::BufferSource;
    use crate::buffer::events::BufferClosed;
    use crate::buffer::events::BufferEdit;
    use crate::buffer::events::BufferEdited;
    use crate::buffer::events::BufferModifiedChanged;
    use crate::buffer::events::BufferRetargeted;
    use crate::buffer::events::BufferSaved;
    use crate::buffer::events::ModifiedChange;
    use crate::buffer::store::BufferHandle;
    use crate::buffer::store::BufferStore;
    use crate::catalog::Catalogs;
    use crate::config::EditorConfig;
    use crate::config::GlobalConfig;
    use crate::config::ThemeConfig;
    use crate::context::Ctx;
    use crate::context::CtxMut;
    use crate::context::EngineEnv;
    use crate::context::EngineParts;
    use crate::context::EventCtx;
    use crate::context::Global;
    use crate::context::InWindow;
    use crate::context::Of;
    use crate::context::WindowLookup;
    use crate::context::factory::CtxFactory;
    use crate::dispatch::Delayed;
    use crate::dispatch::DispatchBus;
    use crate::dispatch::DispatchMessage;
    use crate::dispatch::DispatchSink;
    use crate::dispatch::OnLoop;
    use crate::engine::ServerSnapshot;
    use crate::event::AnyEvent;
    use crate::event::Event;
    use crate::extensions::GlobalExtensions;
    use crate::input::TextIntent;
    use crate::keymap::BindingInvocation;
    use crate::keymap::KeySequence;
    use crate::keymap::KeymapLayer;
    use crate::keymap::KeymapRegistry;
    use crate::keymap::default_leader_sequence;
    use crate::live_config::LiveConfig;
    use crate::live_config::LiveConfigWriter;
    use crate::logging::LoggingConfig;
    use crate::multiplexer::LaunchMode;
    use crate::multiplexer::Multiplexer;
    use crate::multiplexer::MultiplexerError;
    use crate::multiplexer::PaneRequest;
    use crate::plugin::Plugin;
    use crate::plugin::registrar::PluginRegistrar;
    use crate::plugin::wrapper::PluginWrapper;
    use crate::plugin::wrapper::RunnablePlugin;
    use crate::provider::AnyRequest;
    use crate::provider::Registry;
    use crate::runtime::GlobalRuntime;
    use crate::settings::SettingChange;
    use crate::term::TerminalEvent;
    use crate::term::TerminalInputEvent;
    use crate::theme::TERMINAL;
    use crate::tui::widget::Focusable;
    use crate::tui::widget::Renderable;
    use crate::tui::widget::editor::Editor;
    use crate::tui::widget::editor::NoopEditorMovementFactory;
    use crate::tui::widget::editor::movement::EditorMovementFactory;
    use crate::tui::widget::editor::movement::EditorView;
    use crate::tui::widget::editor::recording::step::Over;
    use crate::watch::FileWatcher;
    use crate::window::CursorRenderInfo;
    use crate::window::KeyOutcome;
    use crate::window::SETTLE_PASSES;
    use crate::window::Window;
    use crate::window::WindowOp;
    use crate::window::handle::Handle;

    /// A pane a [`RecordingMultiplexer`] was asked for.
    #[derive(Debug, Clone)]
    #[non_exhaustive]
    pub struct RecordedPane {
        pub mode: LaunchMode,
        pub script: String,
        pub client_env: ClientEnv,
    }

    /// A [`Multiplexer`] that opens nothing and records every pane it was asked for.
    #[derive(Debug, Default)]
    pub struct RecordingMultiplexer {
        panes: Mutex<Vec<RecordedPane>>,
    }

    impl RecordingMultiplexer {
        /// Each pane requested so far, oldest first.
        pub fn panes(&self) -> Vec<RecordedPane> {
            self.panes.lock().clone()
        }
    }

    impl Multiplexer for RecordingMultiplexer {
        fn open_pane(&self, pane: PaneRequest<'_>) -> Result<(), MultiplexerError> {
            self.panes.lock().push(RecordedPane {
                mode: pane.mode,
                script: pane.script.to_owned(),
                client_env: pane.client_env.clone(),
            });
            Ok(())
        }
    }

    /// `plugin` set up as the editor sets it up, registering into `registry`.
    #[cfg(test)]
    pub(crate) fn set_up<P: Plugin>(
        plugin: P,
        registry: &mut Registry,
    ) -> anyhow::Result<PluginWrapper<P>> {
        set_up_with(plugin, &env(EditorConfig::default()).live_config().load().config, registry)
    }

    /// `plugin` set up as the editor sets it up with `config`, registering into `registry`.
    fn set_up_with<P: Plugin>(
        plugin: P,
        config: &GlobalConfig,
        registry: &mut Registry,
    ) -> anyhow::Result<PluginWrapper<P>> {
        let mut actions = ActionRegistryBuilder::new();
        actions.register_linked()?;
        let (mut keymaps, mut catalogs) = Default::default();
        let registrar =
            PluginRegistrar::new(config, &mut actions, &mut keymaps, &mut catalogs, registry);
        PluginWrapper::set_up(plugin, registrar)
    }

    /// An engine's state with no plugins, on keydo's own languages and theme, built once per
    /// process.
    pub fn env(editor: EditorConfig) -> EngineEnv {
        env_and_writer(editor).0
    }

    /// [`env()`], opening panes through `multiplexer`.
    pub fn env_with_multiplexer(
        editor: EditorConfig,
        multiplexer: Arc<dyn Multiplexer>,
    ) -> EngineEnv {
        env_parts(config(editor, multiplexer)).0
    }

    /// [`env()`], its editors moved by `movement` and its keys bound by `keymaps`, for
    /// [`Stage::press`].
    pub fn env_with_movement(
        editor: EditorConfig,
        movement: Arc<dyn EditorMovementFactory>,
        keymaps: KeymapRegistry,
    ) -> EngineEnv {
        let config = GlobalConfig {
            editor,
            ..GlobalConfig::new(movement, Arc::new(RecordingMultiplexer::default()))
        };
        env_with_keys(config, keymaps)
    }

    /// [`env()`] on `config`, its keys bound by `keymaps` with `Leader` standing for
    /// `config.leader`, as an editor's are, for [`Stage::press`].
    ///
    /// # Panics
    ///
    /// If `config.leader` contains the `Leader` key, which an editor would warn of.
    pub fn env_with_keys(config: GlobalConfig, mut keymaps: KeymapRegistry) -> EngineEnv {
        keymaps.set_leader(config.leader.clone()).expect("a leader without the Leader key");
        let mut env = env_parts(Arc::new(config)).0;
        env.keymaps = Arc::new(keymaps);
        env
    }

    /// [`env()`], on `catalogs` rather than what Keydo bundles. A plugin's own `setup` does not
    /// reach the catalogs of an engine, so a test adds what the plugin would.
    pub fn env_with_catalogs(editor: EditorConfig, catalogs: Catalogs) -> EngineEnv {
        let config = config(editor, Arc::new(RecordingMultiplexer::default()));
        let runtime = GlobalRuntime::new(&config.theme, catalogs).expect("runtime");
        env_on(config, Arc::new(runtime)).0
    }

    /// Points each file buffer in `moves` at its new path. Nothing announces the move; a test
    /// delivers the events it needs itself.
    pub fn retarget(buffers: &Arc<BufferStore>, moves: &[(BufferId, PathBuf)]) {
        buffers.retarget(moves);
    }

    /// The layer of `P`'s default keys in `keymaps`, for a test to fill as `P`'s setup does.
    pub fn default_keys<P: Plugin>(keymaps: &mut KeymapRegistry) -> &mut KeymapLayer {
        keymaps.default_keys::<P>()
    }

    /// [`env()`], with `actions` registered in place of the widget actions linked in.
    pub fn env_with_actions(editor: EditorConfig, actions: ActionRegistry) -> EngineEnv {
        env(editor).with_actions(actions)
    }

    /// An environment sharing `shared`'s config, actions, keymaps and providers, with no buffers or
    /// globals of its own, so a test does not register and index its actions again.
    pub fn fresh(shared: &EngineEnv) -> EngineEnv {
        shared.fresh()
    }

    /// An empty buffer store, as an engine starts with.
    pub fn buffer_store() -> Arc<BufferStore> {
        Arc::new(BufferStore::new())
    }

    /// Opens `buffer` in `buffers`, as opening a file does.
    pub fn insert(buffers: &Arc<BufferStore>, buffer: Buffer) -> BufferHandle {
        buffers.insert(buffer)
    }

    /// `name` for `A`, unchecked, as an `alias` method makes it once `A`'s plugin is known to be
    /// there.
    pub fn alias<A: Action>(name: &str) -> Alias {
        Alias::unchecked::<A>(name)
    }

    /// An action registry for a test to fill as the editor's builder does.
    pub struct Actions(ActionRegistryBuilder);

    impl Actions {
        /// No actions yet.
        pub fn new() -> Self {
            Self(ActionRegistryBuilder::new())
        }

        /// Registers every widget and attachment action linked into the test binary.
        pub fn register_linked(&mut self) -> anyhow::Result<()> {
            self.0.register_linked()
        }

        /// Registers the plugin action `A`, as adding its plugin does.
        pub fn register_plugin_action<A>(&mut self) -> anyhow::Result<()>
        where
            A: Action,
            A::Target: PluginTargetOf,
        {
            Ok(self.0.register_plugin_action::<A>()?)
        }

        /// The registry, frozen.
        pub fn finish(self) -> ActionRegistry {
            self.0.finish()
        }
    }

    impl Default for Actions {
        fn default() -> Self {
            Self::new()
        }
    }

    /// Changes a test engine's config, as the engine does when a setting changes.
    pub struct ConfigWriter(LiveConfigWriter);

    impl ConfigWriter {
        /// Makes `config` and `runtime` current together.
        pub fn store(&mut self, config: Arc<GlobalConfig>, runtime: Arc<GlobalRuntime>) {
            self.0.store(config, runtime);
        }

        /// The writer itself, for an engine under test.
        #[cfg(test)]
        pub(crate) fn into_inner(self) -> LiveConfigWriter {
            self.0
        }
    }

    fn config(editor: EditorConfig, multiplexer: Arc<dyn Multiplexer>) -> Arc<GlobalConfig> {
        Arc::new(GlobalConfig {
            editor_movement: Arc::new(NoopEditorMovementFactory),
            editor,
            leader: default_leader_sequence(),
            multiplexer,
            theme: ThemeConfig::new(TERMINAL),
        })
    }

    /// Runs `read` with what a part reads in an empty window configured with `editor`, for a
    /// document laid out on its own.
    pub fn viewing<R>(editor: EditorConfig, read: impl FnOnce(Ctx<'_, InWindow>) -> R) -> R {
        let buffer = Buffer::from_rope_with_source(
            BufferSource::Memory { name: "viewing".into() },
            Rope::new(),
            None,
        );
        Stage::new(env(editor), buffer, Arc::new(NoopDispatchSink)).read_only(read)
    }

    /// Runs `read` with the context a document provider gets, on an engine configured with
    /// `editor`.
    pub fn providing<R>(editor: EditorConfig, read: impl FnOnce(Ctx<'_, Global>) -> R) -> R {
        viewing(editor, |ctx| read(ctx.without_window()))
    }

    /// [`env()`], and the writer that changes its config, as the engine holds it.
    pub fn env_and_writer(editor: EditorConfig) -> (EngineEnv, ConfigWriter) {
        let (env, writer) = env_parts(config(editor, Arc::new(RecordingMultiplexer::default())));
        (env, ConfigWriter(writer))
    }

    fn env_parts(config: Arc<GlobalConfig>) -> (EngineEnv, LiveConfigWriter) {
        static RUNTIME: OnceLock<Arc<GlobalRuntime>> = OnceLock::new();
        let runtime = RUNTIME.get_or_init(|| Arc::new(GlobalRuntime::built_in().expect("runtime")));
        env_on(config, Arc::clone(runtime))
    }

    fn env_on(
        config: Arc<GlobalConfig>,
        runtime: Arc<GlobalRuntime>,
    ) -> (EngineEnv, LiveConfigWriter) {
        let (live_config, writer) = LiveConfig::new(config, runtime);
        let env = EngineEnv::new(EngineParts {
            buffers: buffer_store(),
            live_config,
            actions: Arc::new(widget_actions()),
            keymaps: Arc::new(KeymapRegistry::default()),
            render: Arc::default(),
            globals: GlobalExtensions::new(),
            server_snapshot: ServerSnapshot::new(
                ServerId::new(0),
                LoggingConfig::new(PathBuf::new(), String::new()),
            ),
            watcher: FileWatcher::new().expect("file watcher"),
            cwd: std::env::temp_dir(),
        });
        (env, writer)
    }

    pub struct NoopDispatchSink;

    impl DispatchSink for NoopDispatchSink {
        fn dispatch(&self, _message: DispatchMessage) {}
    }

    /// Keeps what is dispatched to it, in order, for a test to read back.
    #[derive(Default)]
    pub struct Recorder {
        events: Mutex<Vec<AnyEvent>>,
        actions: Mutex<Vec<ActionInvocation>>,
        configures: Mutex<Vec<SettingChange>>,
        later: Mutex<Vec<Delayed>>,
        on_loop: Mutex<Vec<OnLoop>>,
        requests: Mutex<Vec<AnyRequest>>,
    }

    impl Recorder {
        /// The events dispatched since last asked, oldest first.
        pub fn take(&self) -> Vec<AnyEvent> {
            mem::take(&mut self.events.lock())
        }

        /// The `E`s dispatched since last asked, oldest first; other events stay.
        pub fn take_events<E: Event>(&self) -> Vec<E::Payload> {
            let mut events = self.events.lock();
            let (taken, kept): (Vec<_>, Vec<_>) =
                mem::take(&mut *events).into_iter().partition(AnyEvent::is::<E>);
            *events = kept;
            taken.into_iter().filter_map(|event| event.into_payload::<E>().ok()).collect()
        }

        /// The actions dispatched to windows since last asked, oldest first.
        pub fn take_actions(&self) -> Vec<ActionInvocation> {
            mem::take(&mut self.actions.lock())
        }

        /// The params of each `A` dispatched since last asked, oldest first; other actions stay.
        pub fn take_actions_of<A: Action>(&self) -> Vec<Arc<A::Params>> {
            let mut actions = self.actions.lock();
            let (taken, kept): (Vec<_>, Vec<_>) = mem::take(&mut *actions)
                .into_iter()
                .partition(|it| it.action() == ActionId::of::<A>());
            *actions = kept;
            taken.iter().filter_map(ActionInvocation::params_of::<A>).collect()
        }

        /// The setting changes dispatched since last asked, oldest first.
        pub fn take_configures(&self) -> Vec<SettingChange> {
            mem::take(&mut self.configures.lock())
        }

        /// The timers armed since last asked, oldest first, for a test to count or fire.
        pub fn take_later(&self) -> Vec<Delayed> {
            mem::take(&mut self.later.lock())
        }

        /// Core's work sent to the loop since last asked, oldest first, for a test to run.
        #[cfg(test)]
        pub(crate) fn take_on_loop(&self) -> Vec<OnLoop> {
            mem::take(&mut self.on_loop.lock())
        }

        /// The requests for plugins dispatched since last asked, oldest first.
        #[cfg(test)]
        pub(crate) fn take_requests(&self) -> Vec<AnyRequest> {
            mem::take(&mut self.requests.lock())
        }
    }

    impl DispatchSink for Recorder {
        fn dispatch(&self, message: DispatchMessage) {
            match message {
                DispatchMessage::Event(event) => self.events.lock().push(event),
                DispatchMessage::Action { invocation, .. } => self.actions.lock().push(invocation),
                DispatchMessage::Configure(change) => self.configures.lock().push(change),
                DispatchMessage::Later(delayed) => self.later.lock().push(delayed),
                DispatchMessage::OnLoop(on_loop) => self.on_loop.lock().push(on_loop),
                DispatchMessage::Request(request) => self.requests.lock().push(request),
                DispatchMessage::ClientAction { .. } | DispatchMessage::Redraw => {}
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
        /// the engine promises none for them.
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
        actions.register_linked().expect("the widget actions register");
        actions.finish()
    }

    /// The stage's window, for a handler run with no window of its own.
    struct Only<'a>(&'a Window);

    impl WindowLookup for Only<'_> {
        fn window(&self, window_id: WindowId) -> Option<&Window> {
            (self.0.id == window_id).then_some(self.0)
        }
    }

    /// The engine holds no window but the stage's own.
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
        /// Sets `plugin` up, adding its render providers to `env`.
        ///
        /// # Panics
        ///
        /// If `env`'s providers `Arc` has been cloned.
        pub fn new(plugin: P, env: &mut EngineEnv) -> Self {
            let mut registry = Registry::default();
            let config = Arc::clone(&env.live_config.load().config);
            let wrapper = set_up_with(plugin, &config, &mut registry).expect("the plugin sets up");
            env.add_providers(&mut registry);
            Self { wrapper }
        }

        pub fn plugin(&mut self) -> &mut P {
            &mut self.wrapper.instance
        }
    }

    /// One window over one buffer, driven the way the engine drives it.
    pub struct Stage {
        env: EngineEnv,
        window: Window,
        buffer: BufferHandle,
        dispatch: DispatchBus,
        timers: Arc<Timers>,
        /// Edits followed but not yet announced or taken by [`Stage::edits`].
        unannounced: Vec<BufferEdit>,
    }

    impl Stage {
        /// An 80 by 24 window showing `buffer`, its dispatches handed to `sink` but for its
        /// timers, which [`Self::fire_timers`] fires. A window with no file is rooted at a temp
        /// dir.
        pub fn new(env: EngineEnv, buffer: Buffer, sink: Arc<dyn DispatchSink>) -> Self {
            let timers = Arc::new(Timers::new(sink));
            let sink: Arc<dyn DispatchSink> = timers.clone();
            let env = env.with_cwd(std::env::temp_dir());
            let buffer = env.buffers().insert(buffer);
            let shown = env.buffers().get_from_handle(&buffer);
            let window = Window::new_with_active_buffer(
                80,
                24,
                shown,
                buffer.clone(),
                Arc::clone(&sink),
                None,
                None,
                ClientEnv::default(),
                &env,
            );
            Self {
                env,
                window,
                buffer,
                dispatch: DispatchBus::new(sink),
                timers,
                unannounced: Vec::new(),
            }
        }

        /// The stage with `cwd` as where a window with no file is rooted.
        pub fn rooted_at(mut self, cwd: impl Into<PathBuf>) -> Self {
            let cwd = cwd.into();
            self.window.reroot(&self.env.cwd, &cwd);
            self.env.cwd = cwd;
            self
        }

        pub fn env(&self) -> &EngineEnv {
            &self.env
        }

        pub fn env_mut(&mut self) -> &mut EngineEnv {
            &mut self.env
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

        /// Gives the window's terminal focus, or takes it away.
        pub fn set_active(&mut self, active: bool) {
            self.window.set_active(active);
        }

        pub fn buffer(&self) -> &BufferHandle {
            &self.buffer
        }

        /// The main widget; panics if it is not a `W`.
        pub fn main<W: Focusable>(&self) -> Handle<W> {
            self.window.main_widget_info().typed::<W>().expect("the main widget is a `W`").handle()
        }

        /// Runs `handler` as a plugin action runs in the window, then applies, settles and flushes
        /// as the engine does.
        pub fn handle<R>(&mut self, handler: impl FnOnce(&mut CtxMut<'_, InWindow>) -> R) -> R {
            let (result, ops) = {
                let factory = CtxFactory::new(&self.env, &self.dispatch, &NoOtherWindows);
                factory.in_window(&self.window, handler)
            };
            self.finish(ops);
            result
        }

        /// Runs `handler` with no window, as a handler for a global event runs.
        pub fn handle_windowless<R>(
            &mut self,
            handler: impl FnOnce(&mut CtxMut<'_, Global>) -> R,
        ) -> R {
            let (result, ops) = {
                let lookup = Only(&self.window);
                let factory = CtxFactory::new(&self.env, &self.dispatch, &lookup);
                factory.windowless(handler)
            };
            self.finish(ops);
            result
        }

        /// What a part in the window reads, outside any layout pass.
        pub fn read_only<R>(&self, read: impl FnOnce(Ctx<'_, InWindow>) -> R) -> R {
            let factory = CtxFactory::new(&self.env, &self.dispatch, &NoOtherWindows);
            factory.read(&self.window, read)
        }

        /// Runs `handler` on the focused widget as a widget action runs; panics if it is not a
        /// `W`.
        pub fn act<W: Focusable, R>(
            &mut self,
            handler: impl FnOnce(&mut W, &mut CtxMut<'_, Of<W>>) -> R,
        ) -> R {
            let focused = self.window.focused_widget().typed::<W>().expect("a focused `W`");
            self.act_on(focused.handle(), handler)
        }

        /// Runs `handler` on the widget `handle` names as a widget action runs; panics if it is
        /// gone.
        pub fn act_on<W: Renderable, R>(
            &mut self,
            handle: Handle<W>,
            handler: impl FnOnce(&mut W, &mut CtxMut<'_, Of<W>>) -> R,
        ) -> R {
            let (result, ops) = {
                let factory = CtxFactory::new(&self.env, &self.dispatch, &NoOtherWindows);
                factory
                    .with_widget(&mut self.window, handle.id(), |widget| widget.run(handler))
                    .and_then(|(result, ops)| Some((result?, ops)))
                    .expect("the widget is in the window")
            };
            self.finish(ops);
            result
        }

        /// Runs `run` on `host`'s newest `A` and on `host`, as an attachment action runs;
        /// `false` if there is none.
        pub fn act_attached<A: Attachment>(
            &mut self,
            host: Handle<A::Widget>,
            run: impl FnOnce(&mut A, &mut A::Widget, &mut CtxMut<'_, Of<A::Widget>>) -> AttachmentFlow,
        ) -> bool {
            let attachment_type = TypeId::of::<A>();
            let Some(id) = self.window.newest_live_attachment(host.id(), attachment_type) else {
                return false;
            };
            let (result, ops) = {
                let factory = CtxFactory::new(&self.env, &self.dispatch, &NoOtherWindows);
                let dispatched = factory.with_attachment(
                    &mut self.window,
                    id,
                    attachment_type,
                    |state, widget| {
                        let attachment = state.downcast_mut::<A>().expect("an `A`");
                        let ran =
                            widget.run::<A::Widget, _>(|widget, ctx| run(attachment, widget, ctx));
                        Ok(ran.expect("its widget"))
                    },
                );
                let Some(dispatched) = dispatched else { return false };
                dispatched
            };
            self.finish(ops);
            result.is_ok()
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

        /// Hands the window's widgets an `E` as the engine does; `true` when one of them took it.
        pub fn tell<E: Event>(&mut self, payload: E::Payload) -> bool {
            let event = self.event::<E>(payload);
            self.tell_event(&event)
        }

        /// An `E` as it is dispatched: in this window when it is scoped to one.
        fn event<E: Event>(&self, payload: E::Payload) -> AnyEvent {
            let in_window = TypeId::of::<E::Scope>() == TypeId::of::<InWindow>();
            AnyEvent::erased::<E>(in_window.then_some(self.window.id), payload)
        }

        fn tell_event(&mut self, event: &AnyEvent) -> bool {
            let (heard, ops) = {
                let factory = CtxFactory::new(&self.env, &self.dispatch, &NoOtherWindows);
                self.window.dispatch_widget_event(event, &factory)
            };
            self.finish(ops);
            heard.expect("the widgets handle the event")
        }

        /// Hands `payload` to `plugged`'s handlers for `E`, as [`Self::deliver_event`] does.
        pub fn deliver<E: Event, P: Plugin>(
            &mut self,
            plugged: &mut Plugged<P>,
            payload: E::Payload,
        ) {
            let event = self.event::<E>(payload);
            self.deliver_event(plugged, event);
        }

        /// Hands `event` to `plugged`'s handlers for it, in the window it is for or none.
        pub fn deliver_event<P: Plugin>(&mut self, plugged: &mut Plugged<P>, event: AnyEvent) {
            let wrapper = &mut plugged.wrapper;
            let expect = "the plugin handles the event";
            match event.window() {
                Some(_) => self.handle(|ctx| {
                    let ctx = EventCtx::InWindow(ctx);
                    wrapper.handle_event(event.event_type, &*event.payload, ctx).expect(expect);
                }),
                None => self.handle_windowless(|ctx| {
                    let ctx = EventCtx::Global(ctx);
                    wrapper.handle_event(event.event_type, &*event.payload, ctx).expect(expect);
                }),
            }
        }

        /// Presses `keys`, written as in a binding, through the keymaps to the focused widget, or
        /// to an action of an earlier key that waits for one. An action of a plugin goes to the
        /// stage's sink, as the stage runs none.
        pub fn press(&mut self, keys: &str) {
            let keys = KeySequence::parse(keys).expect("the keys parse");
            for chord in keys.chords_only().expect("keys with no leader") {
                if self.window.claiming_action().is_some() {
                    let (result, ops) = CtxFactory::new(&self.env, &self.dispatch, &NoOtherWindows)
                        .feed_claim(&mut self.window, chord);
                    result.expect("the action takes the key");
                    self.finish(ops);
                    continue;
                }
                let event = CrosstermEvent::Key(chord.to_crossterm());
                let focused = self.window.focused_widget();
                let (mode, counts) = (focused.mode(), focused.mode().counts());
                let trie = self.window.keymap(self.env.keymaps());
                for outcome in self.window.on_key(Some(chord), event, &trie, mode, counts) {
                    match outcome {
                        KeyOutcome::Replay(event) => self.terminal(event),
                        KeyOutcome::Invoke { invocation, pending_keys } => {
                            let displaced = self.window.set_keys_in_flight(Some(pending_keys));
                            self.invoke(invocation);
                            self.window.set_keys_in_flight(displaced);
                        }
                    }
                }
            }
        }

        /// Pastes `text` as a terminal does.
        pub fn paste(&mut self, text: &str) {
            self.terminal(CrosstermEvent::Paste(text.to_owned()));
        }

        fn terminal(&mut self, input: CrosstermEvent) {
            let window_id = self.window.id;
            let input = TerminalInputEvent { input };
            self.tell_event(&AnyEvent::new_in::<TerminalEvent>(window_id, input));
        }

        fn invoke(&mut self, invocation: BindingInvocation) {
            let BindingInvocation::Action(invocation) = invocation else {
                panic!("the stage runs only actions");
            };
            let actions = Arc::clone(self.env.actions());
            let handlers = match actions.get(&invocation.action()).map(|action| &action.kind) {
                Some(ActionKind::Widget(handlers)) => handlers,
                Some(ActionKind::Attachment(_)) => panic!("the stage runs no attachment's"),
                Some(ActionKind::Plugin { .. }) | None => {
                    self.dispatch.dispatch_invocation_in(self.window.id, invocation);
                    return;
                }
            };
            let focused = self.window.focused_widget();
            let handler = handlers
                .handler(focused.widget_type(), focused.mode())
                .expect("the action runs on the focused widget");
            let params = invocation.params().evaluate();
            let (result, ops) = {
                let factory = CtxFactory::new(&self.env, &self.dispatch, &NoOtherWindows);
                factory
                    .with_focus_widget(&mut self.window, focused.id(), |widget| {
                        handler.call(widget, params.as_ref())
                    })
                    .expect("the widget is in the window")
            };
            if let Some(claim) = result.expect("the action runs") {
                self.window.claim_key(focused.id(), invocation.action(), claim);
            }
            self.finish(ops);
        }

        /// Types `text` into the editor; see [`Self::input`].
        pub fn type_text(&mut self, text: &str) {
            self.input(TextIntent::Insert(text.into()));
        }

        /// Hands the editor `intent` as a movement would, then settles.
        pub fn input(&mut self, intent: TextIntent) {
            let mode = self.window.focused_widget().mode();
            let id = self.window.main_widget_info().id();
            let configured = self.env.live_config.load();
            let editor = self
                .window
                .widget_any_mut(id)
                .and_then(|widget| widget.downcast_mut::<Editor>())
                .expect("the window shows an editor");
            let edit = {
                let buffer = editor.document.buffer.read();
                let selection = editor.document.selection();
                let view = EditorView::new(
                    &buffer,
                    selection,
                    &configured.config.editor,
                    configured.runtime.languages(),
                    Some(mode),
                    Over::of(editor.replaces_selection()),
                );
                let Some(edit) = view.edit(&intent) else {
                    return;
                };
                edit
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
                    let factory = CtxFactory::new(&self.env, &self.dispatch, &NoOtherWindows);
                    self.window.settle_widgets(&factory)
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

        /// Draws the window as the engine does, returning its cells and where its cursor is.
        pub fn draw_cells(&mut self) -> (Cells, Option<CursorRenderInfo>) {
            let factory = CtxFactory::new(&self.env, &self.dispatch, &NoOtherWindows);
            let mut cells = Cells::empty(self.window.full());
            let cursor = factory.draw(&mut self.window, &mut cells).cursor().cloned();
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

        /// Applies, settles and flushes after a handler, as the engine does.
        fn finish(&mut self, ops: Vec<(WindowId, WindowOp)>) {
            self.apply(ops);
            self.settle();
            self.flush();
        }

        /// Announces what the buffers have done, as the engine does after each unit of work.
        fn flush(&mut self) {
            self.announce_edits();
            for buffer in self.env.buffers.values() {
                let mut buffer = buffer.write();
                if let Some(modified) = buffer.take_modified_change() {
                    let change = ModifiedChange { buffer_id: buffer.id, modified };
                    self.dispatch.dispatch_event::<BufferModifiedChanged>(change);
                }
            }
            for retarget in self.env.buffers().take_retargeted() {
                self.window.follow_retarget(&retarget, &self.env);
                self.dispatch.dispatch_event::<BufferRetargeted>(retarget);
            }
            for saved in self.env.buffers().take_saved() {
                self.dispatch.dispatch_event::<BufferSaved>(saved);
            }
            for buffer_id in self.env.buffers().take_closed() {
                self.dispatch.dispatch_event::<BufferClosed>(buffer_id);
            }
        }

        fn announce_edits(&mut self) {
            self.follow_edits();
            for edit in self.unannounced.drain(..) {
                self.dispatch.dispatch_event::<BufferEdited>(edit);
            }
        }

        fn follow_edits(&mut self) {
            for buffer in self.env.buffers.values() {
                let edits = buffer.write().take_pending_edits();
                self.window.follow_edits(&edits);
                self.unannounced.extend(edits);
            }
        }

        fn apply(&mut self, ops: Vec<(WindowId, WindowOp)>) {
            let id = self.window.id;
            let ops = ops.into_iter().filter(|(window, _)| *window == id).map(|(_, op)| op);
            if let Err(err) = self.window.apply_window_ops(ops.collect(), &self.env) {
                tracing::error!("window op failed: {err}");
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use keydo_types::BufferId;
        use ropey::Rope;

        use super::*;
        use crate::buffer::core::BufferSource;
        use crate::buffer::events::BufferFocused;
        use crate::buffer::events::BufferUnfocused;
        use crate::plugin::registrar::PluginRegistrar;
        use crate::selection::Selection;
        use crate::transaction::Transaction;
        use crate::tui::widget::editor::Editor;
        use crate::window::WindowClosed;

        #[test]
        fn a_settle_follows_an_edit_no_window_made_before_the_widgets_settle() {
            let buffer = Buffer::from_rope_with_source(
                BufferSource::Memory { name: "stage".into() },
                Rope::from_str("abc\n"),
                None,
            );
            let recorder = Arc::new(Recorder::default());
            let mut stage = Stage::new(env(EditorConfig::default()), buffer, recorder.clone());
            let text = stage.env().buffers().get_from_handle(stage.buffer());
            {
                let mut text = text.write();
                let change =
                    Transaction::change(&text.rope, [(0, 0, Some("xx".into()))].into_iter());
                let epoch = text.history.mutation_epoch();
                let configured = stage.env().live_config.load();
                let loader = configured.runtime.languages();
                text.apply(change.changes(), epoch, loader).expect("applies");
            }

            stage.settle();

            let selection = stage.handle(|ctx| {
                ctx.read_main::<Editor>().map(|editor| editor.document.selection().clone())
            });
            assert_eq!(selection, Some(Selection::point(2)), "moved past the text put before it");
            let announced =
                recorder.take().iter().filter(|event| event.payload.is::<BufferEdit>()).count();
            assert_eq!(announced, 1, "and announced as the runner announces it");
        }

        /// Records the window each focus change reached it in.
        #[derive(Default)]
        struct FocusWatcher {
            heard: Vec<(&'static str, BufferId, WindowId)>,
        }

        impl Plugin for FocusWatcher {
            type Requires = ();

            fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
                registrar.on::<BufferFocused>().call(|watcher, buffer, ctx| {
                    watcher.heard.push(("focused", *buffer, ctx.window_id()));
                    Ok(())
                });
                registrar.on::<BufferUnfocused>().call(|watcher, buffer, ctx| {
                    watcher.heard.push(("unfocused", *buffer, ctx.window_id()));
                    Ok(())
                });
                Ok(())
            }
        }

        #[test]
        fn showing_another_buffer_tells_that_windows_handlers_which_left_and_which_came() {
            let buffer = Buffer::from_rope_with_source(
                BufferSource::Memory { name: "first".into() },
                Rope::from_str("one\n"),
                None,
            );
            let recorder = Arc::new(Recorder::default());
            let mut stage = Stage::new(env(EditorConfig::default()), buffer, recorder.clone());
            let mut watcher = Plugged::new(FocusWatcher::default(), stage.env_mut());
            let first = stage.buffer().id();
            let second = stage.env().buffers().insert(Buffer::from_rope_with_source(
                BufferSource::Memory { name: "second".into() },
                Rope::from_str("two\n"),
                None,
            ));
            let second_id = second.id();
            recorder.take();

            stage.handle(|ctx| ctx.set_active_buffer(second));
            for event in recorder.take() {
                if event.is::<BufferFocused>() || event.is::<BufferUnfocused>() {
                    stage.deliver_event(&mut watcher, event);
                }
            }

            let window = stage.window().id();
            assert_eq!(
                watcher.plugin().heard,
                [("unfocused", first, window), ("focused", second_id, window)]
            );
        }

        #[test]
        fn taking_one_kind_of_event_leaves_the_others() {
            let recorder = Arc::new(Recorder::default());
            let bus = DispatchBus::new(recorder.clone());
            let (first, second) = (WindowId::new(1), WindowId::new(2));
            bus.dispatch_event::<WindowClosed>(first);
            let change = ModifiedChange::new(BufferId::new(3), true);
            bus.dispatch_event::<BufferModifiedChanged>(change);
            bus.dispatch_event::<WindowClosed>(second);

            assert_eq!(recorder.take_events::<WindowClosed>(), [first, second]);
            let left = recorder.take();
            assert_eq!(left.len(), 1);
            assert!(left[0].is::<BufferModifiedChanged>());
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
