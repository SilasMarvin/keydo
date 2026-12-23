//! The format pipeline end to end: requests reach a plugin's formatter through the runner, and
//! answers and timeouts come back through it, against a formatter the test answers by hand.

use std::fs;
use std::path::Path;

use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::action::registry::ActionRegistryBuilder;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::disk::check_disk;
use keydo_core::buffer::save;
use keydo_core::buffer::save::AfterSave;
use keydo_core::buffer::save::SaveTarget;
use keydo_core::buffer::shared::SharedBuffer;
use keydo_core::buffer::store::BufferHandle;
use keydo_core::catalog::Catalogs;
use keydo_core::config::EditorConfig;
use keydo_core::config::FormatConfig;
use keydo_core::config::ThemeConfig;
use keydo_core::formatting;
use keydo_core::formatting::FormatError;
use keydo_core::formatting::FormatOutput;
use keydo_core::formatting::FormatReply;
use keydo_core::formatting::FormatRequest;
use keydo_core::formatting::plumbing::FormatterRegistry;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::keymap::ParamsSource;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::plugin::registrar::Registries;
use keydo_core::plugin::wrapper::PluginWrapper;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::selection::Selection;
use keydo_core::syntax::config::LanguageConfig;
use keydo_core::test::runtime;
use keydo_core::theme::TERMINAL;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::editor::Editor;
use ropey::Rope;
use tempfile::TempDir;

use super::*;

type Log = Arc<Mutex<Vec<String>>>;

/// A request the test formatter was given, to answer by hand.
struct Asked {
    formatter: String,
    request: FormatRequest,
    reply: FormatReply,
}

impl Asked {
    fn text(&self) -> String {
        self.request.text.to_string()
    }

    /// Answers with the text in capitals.
    fn shout(self) {
        let text = self.text().to_uppercase();
        self.reply.send(Ok(FormatOutput::Text(Rope::from(text))));
    }

    fn answer(self, result: Result<FormatOutput, FormatError>) {
        self.reply.send(result);
    }
}

/// How many requests `first` takes at once.
const FIRST_MAX_IN_FLIGHT: usize = 2;

/// Registers `first` and `second`, keeps what each is asked, and notes saves, notifications and
/// cancelled requests.
struct Formatters {
    asked: Arc<Mutex<Vec<Asked>>>,
    log: Log,
}

impl Plugin for Formatters {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        for name in ["first", "second"] {
            // Named at runtime, as formatters a user defines are.
            let formatter = String::from(name);
            let registration = registrar.register_formatter(
                formatter.clone(),
                move |plugin, request, reply, _| {
                    let formatter = formatter.clone();
                    plugin.asked.lock().push(Asked { formatter, request, reply });
                },
            );
            let registration = registration.on_cancel(move |plugin, _, _| {
                plugin.log.lock().push(format!("cancelled {name}"));
            });
            if name == "first" {
                registration
                    .default_for(|language| language.name() == "deflt")
                    .max_in_flight(FIRST_MAX_IN_FLIGHT);
            }
        }
        registrar.on::<BufferSaved>().call(|plugin, saved, _| {
            let name = saved.path.file_name().expect("a file").to_string_lossy();
            plugin.log.lock().push(format!("saved {name}"));
            Ok(())
        });
        registrar.on::<UserNotification>().call(|plugin, notification, _| {
            plugin.log.lock().push(format!("notified {}", notification.message));
            Ok(())
        });
        Ok(())
    }
}

/// Runs what its words say in the focused editor: `save`, `save <n>` (then `then <n>`),
/// `format`, `undo`, `select <char>` and `cursor`, which notes where the cursor is.
struct Do;

impl Action for Do {
    const ID: &'static str = "test.format.do";
    const TITLE: &'static str = "Do";
    const DESCRIPTION: &'static str = "Saves, formats or undoes in the focused editor.";
    const CATEGORY: &'static str = "test";
    type Params = String;
    type Target = WidgetTarget<Editor>;
}

/// Notes `then <n>`, for a save to run once written.
struct Then;

impl Action for Then {
    const ID: &'static str = "test.format.then";
    const TITLE: &'static str = "Then";
    const DESCRIPTION: &'static str = "Notes that it ran.";
    const CATEGORY: &'static str = "test";
    type Params = String;
    type Target = WidgetTarget<Editor>;
}

fn invocation<A: Action<Params = String>>(words: &str) -> ActionInvocation {
    ActionInvocation::new(
        ActionId::of::<A>(),
        ParamsSource::static_value(words.to_owned()),
        Some(WidgetDispatch::Focused),
    )
}

fn then(window_id: WindowId, n: u32) -> AfterSave {
    AfterSave::new(window_id, invocation::<Then>(&n.to_string()))
}

fn language(name: &str, extension: &str, formatters: Option<&[&str]>) -> LanguageConfig {
    let mut language = LanguageConfig::new(name);
    language.file_types = vec![extension.into()];
    language.formatters = formatters.map(|names| names.iter().map(|&name| name.into()).collect());
    language
}

/// Holds timeouts until the test fires them, and sends answers straight to the channel.
struct HeldTimeouts {
    tx: mpsc::UnboundedSender<ServerMsg>,
    held: Mutex<Vec<FormatMessage>>,
}

impl FormatPort for HeldTimeouts {
    fn send(&self, message: FormatMessage) {
        // Closed only as the bench drops, when a reply still held answers as it goes.
        let _ = self.tx.send(ServerMsg::Format { message });
    }

    fn send_after(&self, _delay: Duration, message: FormatMessage) {
        self.held.lock().push(message);
    }
}

/// A runner with the test formatters, languages that list them, and files to save.
struct Bench {
    runner: ServerRunner,
    rx: mpsc::UnboundedReceiver<ServerMsg>,
    port: Arc<HeldTimeouts>,
    asked: Arc<Mutex<Vec<Asked>>>,
    log: Log,
    dir: TempDir,
}

impl Bench {
    /// Format-on-save on, with trimming.
    fn new() -> Self {
        let mut format = FormatConfig::default();
        format.on_save = true;
        format.trim_trailing_whitespace = true;
        Self::with(format)
    }

    fn with(format: FormatConfig) -> Self {
        let asked = Arc::default();
        let log = Log::default();
        let plugin = Formatters { asked: Arc::clone(&asked), log: Arc::clone(&log) };
        let mut catalogs = Catalogs::new();
        let languages = catalogs.catalog_mut::<LanguageConfig>();
        languages.add(language("fmt", "kfmt", Some(&["first", "second"]))).expect("new");
        languages.add(language("off", "koff", Some(&[]))).expect("new");
        languages.add(language("deflt", "kdft", None)).expect("new");
        let mut actions = ActionRegistryBuilder::new();
        let registry = Arc::new(FormatterRegistry::default());
        let config =
            GlobalConfig::clone(&runtime::env(EditorConfig::default()).live_config().load().config);
        let mut keymaps = KeymapRegistry::default();
        let registries = Registries { formatters: Arc::clone(&registry), ..Registries::default() };
        let registrar =
            PluginRegistrar::new(&config, &mut actions, &mut keymaps, &mut catalogs, registries);
        let wrapper = PluginWrapper::set_up(plugin, registrar).expect("the plugin sets up");
        register_actions(&mut actions, &log);
        let actions = actions.finish().expect("the actions register");

        let runtime = GlobalRuntime::new(&ThemeConfig::new(TERMINAL), catalogs).expect("runtime");
        let runtime = runtime.with_formatters(&registry).expect("every name is registered");
        let mut editor = EditorConfig::default();
        editor.format = format;
        let (env, writer) = runtime::env_and_writer_on(editor, runtime);
        let env = env.with_actions(actions);
        let plugins = PluginRegistry::new(vec![Box::new(wrapper)], env.actions()).expect("owned");
        let (tx, rx) = mpsc::unbounded_channel();
        let mut runner = ServerRunner::new(env, writer, plugins, tx.clone(), None).expect("runner");
        let port = Arc::new(HeldTimeouts { tx, held: Mutex::default() });
        runner.format_port = port.clone();
        let dir = tempfile::tempdir().expect("tempdir");
        Self { runner, rx, port, asked, log, dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().canonicalize().expect("canonical").join(name)
    }

    /// Opens a file holding `text` in a window of its own.
    fn open(&mut self, name: &str, text: &str) -> (BufferId, WindowId) {
        let handle = self.load(name, text);
        let id = handle.id();
        (id, self.show(handle))
    }

    fn load(&mut self, name: &str, text: &str) -> BufferHandle {
        let path = self.path(name);
        fs::write(&path, text).expect("write");
        let configured = self.runner.env.live_config().load();
        let buffer = Buffer::builder()
            .with_languages(configured.runtime.languages())
            .from_file(path)
            .build()
            .expect("buffer");
        self.runner.env.buffers().insert(buffer)
    }

    fn show(&mut self, handle: BufferHandle) -> WindowId {
        let (transport, _server) = tarpc::transport::channel::unbounded();
        let client = KeydoClientClient::new(client::Config::default(), transport).spawn();
        let buffer = self.runner.env.buffers().get_from_handle(&handle);
        let window = Window::new_with_active_buffer(
            80,
            24,
            buffer,
            handle,
            self.runner.dispatch_sink.clone(),
            None,
            None,
            &self.runner.env,
        );
        let window_id = window.id();
        let state = WindowState { window, client, last_buffer: None, active_claim: None };
        self.runner.windows.insert(window_id, state);
        window_id
    }

    fn buffer(&self, id: BufferId) -> SharedBuffer {
        self.runner.env.buffers().get(id).expect("open")
    }

    fn text(&self, id: BufferId) -> String {
        self.buffer(id).read().rope().to_string()
    }

    fn on_disk(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).expect("read")
    }

    /// Inserts `text` at `at` as an edit no window made, and moves the editors through it.
    fn type_at(&mut self, id: BufferId, at: usize, text: &str) {
        {
            let buffer = self.buffer(id);
            let mut buffer = buffer.write();
            let txn = Transaction::change(buffer.rope(), [(at, at, Some(text.into()))].into_iter());
            let epoch = buffer.history().mutation_epoch();
            let configured = self.runner.env.live_config().load();
            buffer.apply(txn.changes(), epoch, configured.runtime.languages()).expect("typed");
        }
        self.runner.follow_edits();
    }

    /// Runs `batch` as the run loop does, on the loop.
    async fn run(&mut self, batch: Vec<ServerMsg>) {
        let loop_id = self.runner.dispatch_sink.loop_id;
        ON_LOOP.scope(loop_id, self.runner.run_batch(batch.into())).await;
    }

    async fn act(&mut self, window_id: WindowId, words: &str) {
        let invocation = invocation::<Do>(words);
        let message = DispatchMessage::Action { window_id, invocation };
        self.run(vec![ServerMsg::Dispatch { message }]).await;
    }

    /// Runs `run` on the loop as a windowless handler, and all it leads to.
    async fn windowless(&mut self, run: impl FnOnce(&mut CtxMut<'_, Global>)) {
        let loop_id = self.runner.dispatch_sink.loop_id;
        let runner = &mut self.runner;
        ON_LOOP
            .scope(loop_id, async move {
                runner.with_windowless(run);
                runner.flush_buffer_events();
                runner.run_batch(VecDeque::new()).await;
            })
            .await;
    }

    /// Handles everything queued by now, and what that queues, without waiting.
    async fn pump(&mut self) {
        loop {
            let mut batch = Vec::new();
            while let Ok(message) = self.rx.try_recv() {
                batch.push(message);
            }
            if batch.is_empty() {
                return;
            }
            self.run(batch).await;
        }
    }

    /// Handles what arrives until the log has `count` entries starting with `prefix`.
    async fn until(&mut self, count: usize, prefix: &str) {
        loop {
            self.pump().await;
            if self.logged(prefix).len() >= count {
                return;
            }
            // A guard against a hang, not a wait the test depends on.
            let next = tokio::time::timeout(Duration::from_secs(30), self.rx.recv()).await;
            let message = next.expect("waited too long for the log").expect("the channel is open");
            self.run(vec![message]).await;
        }
    }

    fn logged(&self, prefix: &str) -> Vec<String> {
        self.log.lock().iter().filter(|entry| entry.starts_with(prefix)).cloned().collect()
    }

    fn asked(&self) -> Vec<Asked> {
        std::mem::take(&mut *self.asked.lock())
    }

    fn only_asked(&self) -> Asked {
        let mut asked = self.asked();
        assert_eq!(asked.len(), 1, "one request");
        asked.pop().expect("one")
    }

    async fn fire_timeouts(&mut self) {
        for message in std::mem::take(&mut *self.port.held.lock()) {
            self.port.tx.send(ServerMsg::Format { message }).expect("open");
        }
        self.pump().await;
    }

    /// Saves buffer `id` as `name`, then `then`; panics if the Save As is refused at once.
    async fn save_as(&mut self, id: BufferId, name: &str, then: Option<AfterSave>) {
        let to = self.path(name);
        self.windowless(|ctx| {
            let target = SaveTarget::prepare(ctx.buffers(), id, to).expect("available");
            target.save(then, ctx).expect("asked");
        })
        .await;
    }

    fn held_path(&self, id: BufferId) -> Option<PathBuf> {
        self.buffer(id).read().source().path().map(Path::to_owned)
    }

    async fn cursor(&mut self, window_id: WindowId) -> usize {
        self.act(window_id, "cursor").await;
        let noted = self.logged("cursor ");
        let last = noted.last().expect("noted");
        last["cursor ".len()..].parse().expect("a number")
    }
}

fn register_actions(actions: &mut ActionRegistryBuilder, log: &Log) {
    let noting = Arc::clone(log);
    actions
        .register_widget_action::<Do>(None, move |editor, words, ctx| {
            let words: Vec<&str> = words.split(' ').collect();
            match words.as_slice() {
                ["save"] => save::request_save(&editor.document().buffer().clone(), None, ctx),
                ["save", n] => {
                    let after = then(ctx.window_id(), n.parse().expect("a number"));
                    save::request_save(&editor.document().buffer().clone(), Some(after), ctx);
                }
                ["format"] => formatting::request_format(editor, ctx),
                ["undo"] => assert!(editor.undo(ctx.runtime()), "undone"),
                ["select", at] => editor.set_selection(Selection::point(at.parse().expect("char"))),
                ["cursor"] => {
                    let buffer = editor.document().buffer().clone();
                    let rope = buffer.read().rope().clone();
                    let cursor = editor.document().selection().primary().cursor(rope.slice(..));
                    noting.lock().push(format!("cursor {cursor}"));
                }
                _ => panic!("unknown words {words:?}"),
            }
            Ok(WidgetActionOutcome::done())
        })
        .expect("do registers");
    let noting = Arc::clone(log);
    actions
        .register_widget_action::<Then>(None, move |_, n, _| {
            noting.lock().push(format!("then {n}"));
            Ok(WidgetActionOutcome::done())
        })
        .expect("then registers");
}

#[tokio::test]
async fn a_formatted_save_writes_the_format_and_cleanups_as_one_undo_step() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b ");

    bench.act(window, "save").await;
    let asked = bench.only_asked();
    assert_eq!(asked.formatter, "first");
    assert_eq!(asked.text(), "b a\n", "the text as it was when the save was asked for");
    assert_eq!(asked.request.path.as_deref(), Some(bench.path("a.kfmt").as_path()));
    assert_eq!(bench.on_disk("a.kfmt"), "a\n", "nothing is written before the answer");
    asked.answer(Ok(FormatOutput::Text(Rope::from("B  A \n"))));
    bench.until(1, "saved").await;

    assert_eq!(bench.on_disk("a.kfmt"), "B  A\n", "formatted, then trimmed");
    assert!(!bench.buffer(id).read().is_modified());
    assert!(bench.logged("notified").is_empty());
    bench.act(window, "undo").await;
    assert_eq!(bench.text(id), "b a\n", "one undo takes back the format and the cleanup");
    bench.act(window, "undo").await;
    assert_eq!(bench.text(id), "a\n", "the next takes back what was typed");
}

#[tokio::test]
async fn a_cursor_stays_on_its_text_through_a_formatted_save() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n    foo\n");
    bench.act(window, "select 7").await;
    bench.type_at(id, 0, "x");
    assert_eq!(bench.cursor(window).await, 8, "the cursor follows the typing to the first `o`");

    bench.act(window, "save").await;
    bench.only_asked().answer(Ok(FormatOutput::Text(Rope::from("xa\n  foo\n"))));
    bench.until(1, "saved").await;

    assert_eq!(bench.on_disk("a.kfmt"), "xa\n  foo\n");
    assert_eq!(bench.cursor(window).await, 6, "still on the first `o`");
}

#[tokio::test]
async fn an_unavailable_formatter_falls_back_to_the_next() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b");

    bench.act(window, "save").await;
    bench.only_asked().answer(Err(FormatError::unavailable("no server")));
    bench.pump().await;
    let asked = bench.only_asked();
    assert_eq!(asked.formatter, "second");
    asked.shout();
    bench.until(1, "saved").await;

    assert_eq!(bench.on_disk("a.kfmt"), "BA\n");
    assert!(bench.logged("notified").is_empty(), "falling back is not a failure");
}

#[tokio::test]
async fn a_failed_formatter_stops_and_the_save_writes_the_cleaned_text() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b ");

    bench.act(window, "save 1").await;
    bench.only_asked().answer(Err(FormatError::failed("boom")));
    bench.until(1, "then").await;

    assert!(bench.asked().is_empty(), "the second formatter is not tried");
    assert_eq!(bench.on_disk("a.kfmt"), "b a\n", "cleaned up, not formatted");
    assert_eq!(bench.logged("notified"), ["notified a.kfmt not formatted: first failed: boom"]);
    assert_eq!(
        *bench.log.lock(),
        ["notified a.kfmt not formatted: first failed: boom", "saved a.kfmt", "then 1"]
    );
}

#[tokio::test]
async fn a_formatter_that_times_out_is_cancelled_and_the_save_goes_on() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b");

    bench.act(window, "save 1").await;
    let asked = bench.only_asked();
    assert!(!asked.reply.is_cancelled());
    bench.fire_timeouts().await;
    assert!(asked.reply.is_cancelled(), "the formatter can stop");
    bench.until(1, "then").await;
    asked.shout();
    bench.pump().await;

    assert_eq!(bench.on_disk("a.kfmt"), "ba\n", "the late answer is ignored");
    assert_eq!(bench.text(id), "ba\n");
    assert_eq!(
        bench.logged("notified"),
        ["notified a.kfmt not formatted: first timed out after 2s"]
    );
    assert_eq!(bench.logged("saved"), ["saved a.kfmt"]);
}

#[tokio::test]
async fn a_reply_dropped_unsent_counts_as_failed() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b");

    bench.act(window, "save").await;
    drop(bench.only_asked());
    bench.until(1, "saved").await;

    assert!(bench.asked().is_empty(), "no fallback");
    assert_eq!(bench.on_disk("a.kfmt"), "ba\n");
    assert_eq!(
        bench.logged("notified"),
        ["notified a.kfmt not formatted: first failed: it gave no answer"]
    );
}

#[tokio::test]
async fn typing_during_a_format_saves_the_text_asked_for_unformatted() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b ");

    bench.act(window, "save 1").await;
    let asked = bench.only_asked();
    bench.type_at(id, 0, "c");
    asked.shout();
    bench.until(1, "then").await;

    assert_eq!(bench.on_disk("a.kfmt"), "b a\n", "as asked for: no format, no cleanup");
    assert_eq!(bench.text(id), "cb a\n", "the buffer is left as typed");
    assert!(bench.buffer(id).read().is_modified(), "the typing is unsaved");
    assert_eq!(
        bench.logged("notified"),
        ["notified a.kfmt not formatted: it changed while first was formatting"]
    );
}

#[tokio::test]
async fn a_buffer_that_moves_to_another_file_drops_its_format() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b");

    bench.act(window, "save 1").await;
    let asked = bench.only_asked();
    let moved = bench.path("moved.kfmt");
    bench.runner.env.buffers().retarget(&[(id, moved.clone())]);
    asked.shout();
    bench.until(1, "notified Save failed").await;
    bench.pump().await;

    assert_eq!(bench.text(id), "ba\n", "not formatted");
    assert_eq!(bench.on_disk("a.kfmt"), "a\n");
    assert!(!moved.exists());
    assert_eq!(
        bench.logged("notified Save failed"),
        ["notified Save failed: The buffer no longer holds the original document"]
    );
    assert!(bench.logged("then").is_empty());
}

#[tokio::test]
async fn a_newer_save_supersedes_a_pending_format_and_runs_both_continuations() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b");

    bench.act(window, "save 1").await;
    let first = bench.only_asked();
    bench.type_at(id, 0, "c");
    bench.act(window, "save 2").await;
    assert!(first.reply.is_cancelled(), "the older request is cancelled");
    let second = bench.only_asked();
    assert_eq!(second.text(), "cba\n");
    first.answer(Ok(FormatOutput::Text(Rope::from("STALE\n"))));
    bench.pump().await;
    assert_eq!(bench.text(id), "cba\n", "the superseded answer is ignored");
    second.shout();
    bench.until(2, "then").await;

    assert_eq!(bench.on_disk("a.kfmt"), "CBA\n");
    assert_eq!(bench.logged("saved"), ["saved a.kfmt"], "one write");
    assert_eq!(bench.logged("then"), ["then 1", "then 2"]);
    assert!(bench.logged("notified").is_empty());
}

#[tokio::test]
async fn a_failed_write_after_a_format_runs_no_continuation() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b");

    bench.act(window, "save 1").await;
    fs::write(bench.path("a.kfmt"), "external").expect("write");
    bench.only_asked().shout();
    bench.until(1, "notified Save failed").await;
    bench.pump().await;

    assert_eq!(bench.on_disk("a.kfmt"), "external");
    let failed = bench.logged("notified Save failed");
    assert_eq!(failed.len(), 1);
    assert!(failed[0].contains("modified by an external process"), "{failed:?}");
    assert!(bench.logged("then").is_empty());
    assert!(bench.buffer(id).read().is_modified());
}

#[tokio::test]
async fn save_as_to_a_new_path_is_formatted_by_the_destination_language() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.knone", "a \n");
    let destination = bench.path("b.kfmt");

    let to = destination.clone();
    bench
        .windowless(|ctx| {
            let target = SaveTarget::prepare(ctx.buffers(), id, to).expect("available");
            target.save(Some(then(window, 1)), ctx).expect("asked");
        })
        .await;
    let asked = bench.only_asked();
    assert_eq!(asked.request.path.as_deref(), Some(destination.as_path()));
    assert_eq!(asked.request.language.name(), "fmt");
    let held = bench.buffer(id).read().source().path().map(Path::to_owned);
    assert_eq!(held, Some(bench.path("a.knone")), "the path changes only once written");
    assert!(!destination.exists());
    asked.shout();
    bench.until(1, "then").await;

    assert_eq!(bench.on_disk("b.kfmt"), "A\n", "formatted and trimmed by the new path's rules");
    assert_eq!(bench.on_disk("a.knone"), "a \n");
    let held = bench.buffer(id).read().source().path().map(Path::to_owned);
    assert_eq!(held, Some(destination));
    assert!(!bench.buffer(id).read().is_modified());
    assert_eq!(*bench.log.lock(), ["saved b.kfmt", "then 1"]);
}

#[tokio::test]
async fn shutting_down_writes_a_pending_save_unformatted() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b ");

    bench.act(window, "save").await;
    let asked = bench.only_asked();
    bench.run(vec![ServerMsg::Shutdown]).await;
    assert!(asked.reply.is_cancelled());
    bench.until(1, "saved").await;

    assert_eq!(bench.on_disk("a.kfmt"), "b a\n", "the text asked for, as it was");
}

#[tokio::test]
async fn an_empty_formatter_list_turns_formatting_off_and_none_takes_the_defaults() {
    let mut bench = Bench::new();
    let (off, off_window) = bench.open("a.koff", "a\n");
    let (default, default_window) = bench.open("b.kdft", "b\n");
    bench.type_at(off, 0, "x ");
    bench.type_at(default, 0, "y");

    bench.act(off_window, "save").await;
    assert!(bench.asked().is_empty(), "nothing to ask");
    bench.until(1, "saved").await;
    assert_eq!(bench.on_disk("a.koff"), "x a\n", "cleaned up all the same");

    bench.act(default_window, "save").await;
    let asked = bench.only_asked();
    assert_eq!(asked.formatter, "first", "the default for the language");
    asked.shout();
    bench.until(2, "saved").await;
    assert_eq!(bench.on_disk("b.kdft"), "YB\n");
}

#[tokio::test]
async fn formatting_on_demand_edits_without_saving_and_undoes_to_the_selection() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n    foo \n");
    bench.act(window, "select 7").await;

    bench.act(window, "format").await;
    let asked = bench.only_asked();
    assert_eq!(asked.text(), "a\n    foo \n");
    asked.answer(Ok(FormatOutput::Text(Rope::from("a\n  foo \n"))));
    bench.pump().await;

    assert_eq!(bench.text(id), "a\n  foo \n", "formatted, and no cleanup");
    assert_eq!(bench.on_disk("a.kfmt"), "a\n    foo \n", "not saved");
    assert!(bench.buffer(id).read().is_modified());
    assert_eq!(bench.cursor(window).await, 5, "still on the first `o`");
    bench.act(window, "undo").await;
    assert_eq!(bench.text(id), "a\n    foo \n");
    assert_eq!(bench.cursor(window).await, 7, "the window's selection comes back");
}

#[tokio::test]
async fn formatting_on_demand_without_a_formatter_says_so() {
    let mut bench = Bench::new();
    let (_, window) = bench.open("a.koff", "a\n");

    bench.act(window, "format").await;
    bench.pump().await;

    assert!(bench.asked().is_empty());
    assert_eq!(bench.logged("notified"), ["notified a.koff has no formatter"]);
}

#[tokio::test]
async fn formatting_is_off_unless_format_on_save_is_on() {
    let mut bench = Bench::with(FormatConfig::default());
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b");

    bench.act(window, "save").await;
    assert!(bench.asked().is_empty());
    bench.until(1, "saved").await;
    assert_eq!(bench.on_disk("a.kfmt"), "ba\n");
}

#[tokio::test]
async fn saving_all_limits_requests_per_formatter_and_sends_one_summary() {
    let mut bench = Bench::new();
    let count = FIRST_MAX_IN_FLIGHT + 2;
    let buffers: Vec<SharedBuffer> = (0..count)
        .map(|n| {
            let handle = bench.load(&format!("{n}.kfmt"), "a\n");
            let id = handle.id();
            bench.type_at(id, 0, "b");
            bench.buffer(id)
        })
        .collect();

    bench.windowless(|ctx| save::request_save_all(buffers, ctx)).await;
    let mut asked = bench.asked();
    assert_eq!(asked.len(), FIRST_MAX_IN_FLIGHT, "the rest wait their turn");
    asked.remove(0).answer(Err(FormatError::failed("boom")));
    bench.pump().await;
    asked.extend(bench.asked());
    assert_eq!(asked.len(), FIRST_MAX_IN_FLIGHT, "one answer lets one more in");
    for asked in asked {
        asked.shout();
    }
    bench.pump().await;
    for asked in bench.asked() {
        asked.shout();
    }
    bench.until(1, "notified").await;
    bench.until(count, "saved").await;

    assert_eq!(
        bench.logged("notified"),
        [format!("notified Saved {count} files; not formatted: 0.kfmt (first failed: boom)")]
    );
    assert_eq!(bench.on_disk("0.kfmt"), "ba\n");
    assert_eq!(bench.on_disk("1.kfmt"), "BA\n");
}

#[tokio::test]
async fn a_cancelled_request_reaches_its_formatter_through_the_hook_and_the_reply() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b");

    bench.act(window, "save").await;
    let first = bench.only_asked();
    let cancelled = first.reply.cancelled();
    bench.type_at(id, 0, "c");
    bench.act(window, "save").await;
    bench.pump().await;

    tokio::time::timeout(Duration::from_secs(30), cancelled).await.expect("resolves");
    assert_eq!(bench.logged("cancelled"), ["cancelled first"], "superseded");
    let second = bench.only_asked();
    bench.fire_timeouts().await;
    assert!(second.reply.is_cancelled());
    assert_eq!(bench.logged("cancelled"), ["cancelled first", "cancelled first"], "timed out");
}

#[tokio::test]
async fn a_superseded_request_frees_its_formatters_place_at_once() {
    let mut bench = Bench::new();
    let windows: Vec<(BufferId, WindowId)> = ["a.kfmt", "b.kfmt", "c.kfmt"]
        .into_iter()
        .map(|name| {
            let (id, window) = bench.open(name, "x\n");
            bench.type_at(id, 0, "y");
            (id, window)
        })
        .collect();
    for &(_, window) in &windows[..FIRST_MAX_IN_FLIGHT] {
        bench.act(window, "save").await;
    }
    let (_, last) = windows[FIRST_MAX_IN_FLIGHT];
    bench.act(last, "save").await;
    assert_eq!(bench.asked().len(), FIRST_MAX_IN_FLIGHT, "the last waits its turn");

    let (first, first_window) = windows[0];
    bench.type_at(first, 0, "z");
    bench.act(first_window, "save").await;

    let asked: Vec<String> = bench
        .asked()
        .iter()
        .map(|asked| asked.request.path.as_deref().map(file_name).expect("a file"))
        .collect();
    assert_eq!(asked, ["c.kfmt"], "the waiting request takes the cancelled one's place");
}

fn file_name(path: &Path) -> String {
    path.file_name().expect("a file").to_string_lossy().into_owned()
}

#[tokio::test]
async fn a_reload_fails_a_pending_save_as_with_a_notification() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.knone", "a\n");
    bench.save_as(id, "b.kfmt", Some(then(window, 1))).await;
    let asked = bench.only_asked();

    fs::write(bench.path("a.knone"), "changed\n").expect("change it on disk");
    let buffer = bench.buffer(id);
    let check = std::thread::scope(|scope| scope.spawn(|| check_disk(&buffer)).join())
        .expect("looked")
        .expect("readable")
        .expect("changed");
    bench.runner.settle_disk(id, check);
    bench.until(1, "notified").await;
    asked.shout();
    bench.pump().await;

    assert_eq!(
        bench.logged("notified"),
        ["notified Save failed: The file was reloaded from disk before it was written"]
    );
    assert!(!bench.path("b.kfmt").exists());
    assert_eq!(bench.held_path(id), Some(bench.path("a.knone")));
    assert!(bench.logged("then").is_empty());
}

#[tokio::test]
async fn a_save_while_formatting_on_demand_writes_the_format() {
    let mut bench = Bench::with(FormatConfig::default());
    let (id, window) = bench.open("a.kfmt", "a\n");

    bench.act(window, "format").await;
    let asked = bench.only_asked();
    bench.act(window, "save 1").await;
    bench.pump().await;
    assert!(bench.asked().is_empty(), "the save waits for the format it found");
    asked.shout();
    bench.until(1, "then").await;

    assert_eq!(bench.on_disk("a.kfmt"), "A\n");
    assert_eq!(bench.text(id), "A\n");
    assert!(!bench.buffer(id).read().is_modified());
    assert!(bench.logged("notified").is_empty());
}

#[tokio::test]
async fn a_save_of_edited_text_cancels_an_on_demand_format_and_says_so() {
    let mut bench = Bench::with(FormatConfig::default());
    let (id, window) = bench.open("a.kfmt", "a\n");

    bench.act(window, "format").await;
    let asked = bench.only_asked();
    bench.type_at(id, 0, "b");
    bench.act(window, "save 1").await;
    bench.until(1, "then").await;

    assert!(asked.reply.is_cancelled());
    assert_eq!(bench.on_disk("a.kfmt"), "ba\n");
    assert_eq!(
        bench.logged("notified"),
        ["notified a.kfmt not formatted: it changed while first was formatting"]
    );
}

#[tokio::test]
async fn a_save_as_destination_opened_while_formatting_is_not_written() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.knone", "a\n");
    bench.save_as(id, "b.kfmt", Some(then(window, 1))).await;
    let asked = bench.only_asked();
    let _other = bench.load("b.kfmt", "other\n");

    asked.shout();
    bench.until(1, "notified").await;
    bench.pump().await;

    let notified = bench.logged("notified");
    assert!(notified[0].starts_with("notified Save failed: Already open in Keydo"), "{notified:?}");
    assert_eq!(bench.on_disk("b.kfmt"), "other\n");
    assert_eq!(bench.held_path(id), Some(bench.path("a.knone")));
    assert!(bench.logged("then").is_empty());
}

#[tokio::test]
async fn a_second_save_as_while_the_first_formats_writes_both() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.knone", "a\n");
    let to = bench.path("c.kfmt");
    // Confirmed while the first was still formatting, as a prompt opened then would be.
    let mut second = None;
    bench
        .windowless(|ctx| second = Some(SaveTarget::prepare(ctx.buffers(), id, to).expect("free")))
        .await;
    let second = second.expect("prepared");
    bench.save_as(id, "b.kfmt", Some(then(window, 1))).await;
    let first = bench.only_asked();

    bench.windowless(|ctx| second.save(Some(then(window, 2)), ctx).expect("asked")).await;
    assert!(first.reply.is_cancelled());
    let asked = bench.only_asked();
    assert_eq!(asked.request.path.as_deref(), Some(bench.path("c.kfmt").as_path()));
    asked.shout();
    bench.until(2, "then").await;

    assert_eq!(bench.on_disk("b.kfmt"), "a\n", "written as it was asked for");
    assert_eq!(bench.on_disk("c.kfmt"), "A\n");
    assert_eq!(bench.held_path(id), Some(bench.path("c.kfmt")));
    assert_eq!(
        bench.logged("notified"),
        ["notified b.kfmt not formatted: it was saved again before first answered"]
    );
}

#[tokio::test]
async fn closing_a_buffer_writes_its_pending_save_at_once() {
    let mut bench = Bench::new();
    let handle = bench.load("a.kfmt", "a\n");
    let id = handle.id();
    bench.type_at(id, 0, "b");
    let buffer = bench.buffer(id);
    bench.windowless(|ctx| save::request_save(&buffer, None, ctx)).await;
    let asked = bench.only_asked();

    drop(handle);
    bench.runner.env.buffers().remove(id).expect("closed");
    bench.windowless(|_| {}).await;
    bench.until(1, "saved").await;

    assert!(asked.reply.is_cancelled());
    assert_eq!(bench.on_disk("a.kfmt"), "ba\n");
    assert_eq!(
        bench.logged("notified"),
        ["notified a.kfmt not formatted: it was closed before first answered"]
    );
}

#[tokio::test]
async fn shutting_down_runs_no_continuation_of_a_pending_save() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.knone", "a\n");
    bench.save_as(id, "b.kfmt", Some(then(window, 1))).await;
    let _asked = bench.only_asked();

    bench.run(vec![ServerMsg::Shutdown]).await;
    bench.pump().await;

    assert_eq!(bench.on_disk("b.kfmt"), "a\n");
    assert!(bench.logged("then").is_empty());
}

#[tokio::test]
async fn an_on_demand_format_records_the_selection_as_it_lands() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n    foo\n");
    bench.act(window, "select 7").await;
    bench.act(window, "format").await;
    let asked = bench.only_asked();
    bench.act(window, "select 8").await;

    asked.answer(Ok(FormatOutput::Text(Rope::from("a\n  foo\n"))));
    bench.pump().await;
    assert_eq!(bench.cursor(window).await, 6, "still on the second `o`");
    bench.act(window, "undo").await;

    assert_eq!(bench.text(id), "a\n    foo\n");
    assert_eq!(bench.cursor(window).await, 8, "where the cursor was when the format landed");
}

#[tokio::test]
async fn an_on_demand_format_lands_after_its_window_closes() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    let _held = bench.runner.env.buffers().lease(id).expect("open");
    bench.act(window, "format").await;
    let asked = bench.only_asked();

    bench.runner.close_window(window);
    asked.shout();
    bench.pump().await;

    assert_eq!(bench.text(id), "A\n");
}

#[tokio::test]
async fn a_request_answered_before_it_is_superseded_is_not_cancelled() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b");
    bench.act(window, "save").await;
    let asked = bench.only_asked();

    // The answer is on its way, not yet handled, when the save it answers is overtaken.
    asked.shout();
    bench.type_at(id, 0, "c");
    bench.act(window, "save").await;
    bench.pump().await;

    assert!(bench.logged("cancelled").is_empty(), "{:?}", bench.log.lock());
}

#[tokio::test]
async fn a_reload_drops_a_pending_save_with_a_notice_and_no_continuation() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.act(window, "save 1").await;
    let asked = bench.only_asked();

    fs::write(bench.path("a.kfmt"), "changed\n").expect("change it on disk");
    let buffer = bench.buffer(id);
    let check = std::thread::scope(|scope| scope.spawn(|| check_disk(&buffer)).join())
        .expect("looked")
        .expect("readable")
        .expect("changed");
    bench.runner.settle_disk(id, check);
    bench.until(1, "notified").await;
    asked.shout();
    bench.pump().await;

    assert_eq!(bench.logged("notified"), ["notified Not saved: a.kfmt was reloaded from disk"]);
    assert_eq!(bench.on_disk("a.kfmt"), "changed\n");
    assert!(bench.logged("then").is_empty());
}

#[tokio::test]
async fn saving_all_leaves_out_a_buffer_without_a_file() {
    let mut bench = Bench::with(FormatConfig::default());
    let (id, _) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b");
    let scratch = Buffer::builder().scratch("scratch").build().expect("buffer");
    let scratch = bench.runner.env.buffers().insert(scratch);
    let buffers = vec![bench.buffer(scratch.id()), bench.buffer(id)];

    bench.windowless(|ctx| save::request_save_all(buffers, ctx)).await;
    bench.until(1, "notified").await;

    assert_eq!(bench.logged("notified"), ["notified Saved 1 file"]);
}

#[tokio::test]
async fn a_save_as_says_it_cancelled_a_format_on_demand() {
    let mut bench = Bench::with(FormatConfig::default());
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.act(window, "format").await;
    let asked = bench.only_asked();

    bench.save_as(id, "b.kfmt", None).await;
    bench.pump().await;

    assert!(asked.reply.is_cancelled());
    assert_eq!(
        bench.logged("notified"),
        ["notified a.kfmt not formatted: it was saved before first answered"]
    );
    assert_eq!(bench.on_disk("b.kfmt"), "a\n");
}

#[tokio::test]
async fn shutting_down_has_written_pending_saves_when_it_returns() {
    let mut bench = Bench::new();
    let (id, window) = bench.open("a.kfmt", "a\n");
    bench.type_at(id, 0, "b");
    bench.act(window, "save").await;
    let _asked = bench.only_asked();

    bench.run(vec![ServerMsg::Shutdown]).await;

    assert_eq!(bench.on_disk("a.kfmt"), "ba\n", "written before the loop let go");
    assert!(!bench.buffer(id).read().is_modified());
}
