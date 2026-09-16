use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::thread;

use anyhow::Context as _;
use grep::matcher::Matcher;
use grep::regex::RegexMatcher;
use grep::searcher::SearcherBuilder;
use grep_searcher::sinks::UTF8;
use ignore::WalkBuilder;
use ignore::WalkState;
use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::dispatch::DispatchBus;
use keydo_core::mode::register_mode;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::register_action;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::WidgetId;
use keydo_core_actions::FilePosition;
use keydo_core_actions::OpenFile;
use keydo_core_actions::OpenFileArgs;
use keydo_picker::ColumnSpec;
use keydo_picker::NoOpMatcher;
use keydo_picker::PickerConfig;
use keydo_picker::PickerInjector;
use keydo_picker::PickerItem;
use keydo_picker::PickerRefresh;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;
use keydo_picker::QueryChangeCallback;
use keydo_picker::preview::file::FilePreviewWidget;
use keydo_picker::preview::file::FileTarget;
use parking_lot::Mutex;

// ── Mode ────────────────────────────────────────────────────────────────────

pub struct GrepPickerMode;

register_mode! {
     GrepPickerMode {
        const ID: &'static str = "keydo_picker.grep";
        const TITLE: &'static str = "Live Grep";
        const DESCRIPTION: &'static str = "Live grep picker modal context.";
        type Widget = PickerWidget<NoOpMatcher<GrepItem>, GrepItem>;
    }
}

// ── Actions ─────────────────────────────────────────────────────────────────

pub struct OpenLiveGrep;
impl KeydoAction for OpenLiveGrep {
    const ID: &'static str = "keydo_live_grep.open";
    const TITLE: &'static str = "Open Live Grep";
    const DESCRIPTION: &'static str = "Open the live grep picker in a floating pane.";
    const CATEGORY: &'static str = "Live Grep";
    type Params = ();
    type Target = keydo_core::action::PluginTarget<LiveGrepPlugin>;
}
register_action!(OpenLiveGrep, LiveGrepPlugin::open);

pub struct ShowLiveGrep;
impl KeydoAction for ShowLiveGrep {
    const ID: &'static str = "keydo_live_grep.show";
    const TITLE: &'static str = "Show Live Grep";
    const DESCRIPTION: &'static str = "Show the live grep picker in the current pane.";
    const CATEGORY: &'static str = "Live Grep";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = keydo_core::action::PluginTarget<LiveGrepPlugin>;
}
register_action!(ShowLiveGrep, LiveGrepPlugin::show);

pub struct GrepOpenInCurrent;
impl KeydoAction for GrepOpenInCurrent {
    const ID: &'static str = "keydo_live_grep.open_in_current";
    const TITLE: &'static str = "Open Match in Current Pane";
    const DESCRIPTION: &'static str = "Open the selected grep match in the origin pane.";
    const CATEGORY: &'static str = "Live Grep";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<PickerWidget<NoOpMatcher<GrepItem>, GrepItem>>;
}
register_widget_action_in!(GrepOpenInCurrent, GrepPickerMode, open_in_current);

pub struct GrepOpenInNewPane;
impl KeydoAction for GrepOpenInNewPane {
    const ID: &'static str = "keydo_live_grep.open_in_new_pane";
    const TITLE: &'static str = "Open Match in New Pane";
    const DESCRIPTION: &'static str = "Open the selected grep match in a new pane.";
    const CATEGORY: &'static str = "Live Grep";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<PickerWidget<NoOpMatcher<GrepItem>, GrepItem>>;
}
register_widget_action_in!(GrepOpenInNewPane, GrepPickerMode, open_in_new_pane);

pub struct GrepCancel;
impl KeydoAction for GrepCancel {
    const ID: &'static str = "keydo_live_grep.cancel";
    const TITLE: &'static str = "Cancel Grep";
    const DESCRIPTION: &'static str = "Cancel the picker.";
    const CATEGORY: &'static str = "Live Grep";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<PickerWidget<NoOpMatcher<GrepItem>, GrepItem>>;
}
register_widget_action_in!(
    GrepCancel,
    GrepPickerMode,
    PickerWidget::<NoOpMatcher<GrepItem>, GrepItem>::cancel
);

pub struct GrepNext;
impl KeydoAction for GrepNext {
    const ID: &'static str = "keydo_live_grep.next";
    const TITLE: &'static str = "Next Grep Match";
    const DESCRIPTION: &'static str = "Move to next match.";
    const CATEGORY: &'static str = "Live Grep";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<PickerWidget<NoOpMatcher<GrepItem>, GrepItem>>;
}
register_widget_action_in!(
    GrepNext,
    GrepPickerMode,
    PickerWidget::<NoOpMatcher<GrepItem>, GrepItem>::select_next
);

pub struct GrepPrev;
impl KeydoAction for GrepPrev {
    const ID: &'static str = "keydo_live_grep.prev";
    const TITLE: &'static str = "Previous Grep Match";
    const DESCRIPTION: &'static str = "Move to previous match.";
    const CATEGORY: &'static str = "Live Grep";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<PickerWidget<NoOpMatcher<GrepItem>, GrepItem>>;
}
register_widget_action_in!(
    GrepPrev,
    GrepPickerMode,
    PickerWidget::<NoOpMatcher<GrepItem>, GrepItem>::select_prev
);

// ── GrepItem ────────────────────────────────────────────────────────────────

#[derive(Clone, PartialEq, Eq)]
pub struct GrepItem {
    /// Absolute path, used to open the file.
    path: PathBuf,
    /// Path relative to the workspace root, used for display/filtering.
    rel_path: PathBuf,
    line_num: u64,
    col_num: u64,
    line_text: String,
}

impl PickerItem for GrepItem {
    fn filter_text(&self) -> String {
        format!("{}:{}", self.rel_path.display(), self.line_text)
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new()
            .cell(self.rel_path.display().to_string())
            .cell(format!("{}:{}", self.line_num, self.col_num))
            .cell(&self.line_text)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

// ── GrepSearcher ────────────────────────────────────────────────────────────

/// Manages a grep search that can be cancelled when a new query arrives.
/// Stores the cancel flag and thread handle, allowing cancellation of in-progress searches.
struct GrepSearcher {
    /// Set to true when a new search starts, cancelling the old one.
    cancel_flag: Arc<AtomicBool>,
    /// Handle to the search thread, if one is running.
    thread_handle: Option<thread::JoinHandle<()>>,
}

impl GrepSearcher {
    fn new() -> Self {
        Self { cancel_flag: Arc::new(AtomicBool::new(false)), thread_handle: None }
    }

    /// Cancel any in-progress search.
    fn cancel(&mut self) {
        if let Some(handle) = self.thread_handle.take() {
            self.cancel_flag.store(true, Ordering::Relaxed);
            // Detach the thread - it will exit when it checks the flag
            drop(handle);
        }
    }

    fn search(
        &mut self,
        root: PathBuf,
        query: String,
        injector: &PickerInjector<GrepItem>,
        dispatch: DispatchBus,
    ) {
        self.cancel();

        let cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel_flag_thread = Arc::clone(&cancel_flag);
        let injector = injector.clone();

        let handle = thread::Builder::new()
            .name("keydo.grep-search".into())
            .spawn(move || {
                let matcher = match RegexMatcher::new(&query) {
                    Ok(m) => m,
                    Err(e) => {
                        dispatch.dispatch_event::<UserNotification>(Notification::warning(
                            format!("Invalid regex: {e}"),
                        ));
                        return;
                    }
                };

                WalkBuilder::new(&root).standard_filters(true).build_parallel().run(|| {
                    // Per-worker state. Built fresh because Searcher isn't Clone.
                    let matcher = matcher.clone();
                    let mut searcher = SearcherBuilder::new().line_number(true).build();
                    let injector = injector.clone();
                    let cancel_flag = cancel_flag_thread.clone();
                    let root = root.clone();

                    Box::new(move |result: Result<ignore::DirEntry, ignore::Error>| {
                        if cancel_flag.load(Ordering::Relaxed) {
                            return WalkState::Quit;
                        }

                        let entry = match result {
                            Ok(e) => e,
                            Err(e) => {
                                tracing::debug!("walk error: {e}");
                                return WalkState::Continue;
                            }
                        };

                        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                            return WalkState::Continue;
                        }

                        let path = entry.path().to_path_buf();
                        let rel_path = path.strip_prefix(&root).unwrap_or(&path).to_path_buf();
                        let res = searcher.search_path(
                            &matcher,
                            &path,
                            UTF8(|lnum, line| {
                                if cancel_flag.load(Ordering::Relaxed) {
                                    return Ok(false); // bail out of this file
                                }
                                let col_num = matcher
                                    .find(line.as_bytes())
                                    .ok()
                                    .flatten()
                                    .map(|m| line[..m.start()].chars().count() as u64 + 1)
                                    .unwrap_or(1);
                                injector.push(GrepItem {
                                    path: path.clone(),
                                    rel_path: rel_path.clone(),
                                    line_num: lnum,
                                    col_num,
                                    line_text: line.trim_end_matches(['\r', '\n']).to_string(),
                                });
                                Ok(true)
                            }),
                        );

                        if let Err(e) = res {
                            tracing::debug!("search error in {}: {e}", path.display());
                        }

                        WalkState::Continue
                    })
                        as Box<
                            dyn FnMut(Result<ignore::DirEntry, ignore::Error>) -> WalkState + Send,
                        >
                });
            })
            .expect("failed to spawn grep thread");

        self.cancel_flag = cancel_flag;
        self.thread_handle = Some(handle);
    }
}

impl Drop for GrepSearcher {
    fn drop(&mut self) {
        // Cancel search on drop to avoid dangling thread
        self.cancel();
    }
}

// ── Plugin ──────────────────────────────────────────────────────────────────

pub struct LiveGrepPlugin;

impl Default for LiveGrepPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveGrepPlugin {
    pub fn new() -> Self {
        Self
    }

    fn open(
        &mut self,
        _: &(),
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) -> PluginActionResult {
        let mut command = std::process::Command::new("kdc");
        command.arg("--action").arg("keydo_live_grep.show");
        command.add_server_arg(ctx);
        command.add_origin_window_arg(ctx);
        command.run_in_pane(ctx, LaunchMode::Float)?;
        Ok(PluginActionOutcome::Done)
    }

    fn show(
        &mut self,
        _: &(),
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) -> PluginActionResult {
        let root = ctx.workspace().active_root().clone();
        let dispatch = ctx.dispatch().clone();

        let preview = FilePreviewWidget::new(
            Box::new(|item: &GrepItem| {
                FileTarget::new(item.path.clone(), Some((item.line_num as usize).saturating_sub(1)))
            }),
            &*ctx,
        );
        let config = PickerConfig {
            title: "Live Grep".into(),
            placeholder: "Enter search query…".into(),
            columns: vec![
                ColumnSpec::new(
                    "File",
                    keydo_core::plugin::deps::ratatui::layout::Constraint::Percentage(40),
                )
                .truncate_start(),
                ColumnSpec::new(
                    "Line:Col",
                    keydo_core::plugin::deps::ratatui::layout::Constraint::Length(9),
                ),
                ColumnSpec::new(
                    "Match",
                    keydo_core::plugin::deps::ratatui::layout::Constraint::Percentage(60),
                ),
            ],
            preview: Some(Box::new(preview)),
            debounce_ms: 150,
            recreate_injector_on_query_change: true,
        };

        // Shared searcher - lives as long as the widget
        let searcher = Arc::new(Mutex::new(GrepSearcher::new()));

        let on_query_change: QueryChangeCallback<GrepItem> = Arc::new({
            let root = root.clone();
            let dispatch = dispatch.clone();
            let searcher = Arc::clone(&searcher);
            move |query, injector| {
                searcher.lock().cancel();

                if query.trim().is_empty() {
                    return;
                }

                // Restart search (cancels previous) in a background thread
                searcher.lock().search(root.clone(), query.to_string(), injector, dispatch.clone());
            }
        });

        let (widget, _injector): (PickerWidget<NoOpMatcher<GrepItem>, GrepItem>, _) =
            PickerWidget::new(config, None, Some(on_query_change), dispatch.clone());

        let Some(mut window) = ctx.current_window() else { return Ok(PluginActionOutcome::Done) };
        let handle = window.set_main_focus::<GrepPickerMode>(widget);
        let _ = window.set_focus(handle);

        // TODO: Remove the need to add this here -- the picker should handle this kind of thing
        window
            .on::<PickerRefresh>()
            .target_focus(handle)
            .call(PickerWidget::<NoOpMatcher<GrepItem>, GrepItem>::on_refresh);

        Ok(PluginActionOutcome::Done)
    }
}

impl Plugin for LiveGrepPlugin {
    type Requires = keydo_core::requires![];

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        let layer = registrar
            .keymaps_mut()
            .push_layer(keydo_core::keymap::LayerId::new("keydo_live_grep.defaults"), 10);
        layer.bind::<GrepPickerMode>().action::<GrepOpenInCurrent>().keys("Enter");
        layer.bind::<GrepPickerMode>().action::<GrepOpenInNewPane>().keys("Ctrl+v");
        layer.bind::<GrepPickerMode>().action::<GrepCancel>().keys("Esc");
        layer.bind::<GrepPickerMode>().action::<GrepNext>().keys("Down");
        layer.bind::<GrepPickerMode>().action::<GrepPrev>().keys("Up");
        Ok(())
    }
}

pub fn open_in_current(
    picker_widget: &mut PickerWidget<NoOpMatcher<GrepItem>, GrepItem>,
    widget_id: WidgetId,
    _: &(),
    ctx: &mut dyn keydo_core::context::ExecutionContext,
) -> WidgetActionResult<PickerWidget<NoOpMatcher<GrepItem>, GrepItem>> {
    if let Some(item) = picker_widget.selected_item() {
        let absolute =
            std::path::absolute(&item.path).context("Failed to resolve absolute path")?;
        let request = ActionRequest::typed_plugin::<OpenFile, _>(OpenFileArgs {
            path: absolute,
            position: Some(FilePosition {
                line: item.line_num as usize,
                column: Some(item.col_num as usize),
            }),
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())?
            && let Some(window_id) = ctx.current_window().map(|window| window.origin().window_id)
        {
            ctx.dispatch().dispatch_action_to(window_id, invocation);
        }
    }

    picker_widget.close();
    if let Some(mut window) = ctx.current_window() {
        window.remove_widget(widget_id);
    }
    Ok(WidgetActionOutcome::Done)
}

pub fn open_in_new_pane(
    picker_widget: &mut PickerWidget<NoOpMatcher<GrepItem>, GrepItem>,
    widget_id: WidgetId,
    _: &(),
    ctx: &mut dyn keydo_core::context::ExecutionContext,
) -> WidgetActionResult<PickerWidget<NoOpMatcher<GrepItem>, GrepItem>> {
    if let Some(item) = picker_widget.selected_item() {
        let mut command = std::process::Command::new("kdc");
        command.add_server_arg(ctx);
        let mut file_arg = item.path.as_os_str().to_os_string();
        file_arg.push(format!(":{}:{}", item.line_num, item.col_num));
        command.arg(file_arg);
        command.run_in_pane(ctx, LaunchMode::NewPane)?;
    }

    picker_widget.close();
    if let Some(mut window) = ctx.current_window() {
        window.remove_widget(widget_id);
    }
    Ok(WidgetActionOutcome::Done)
}
