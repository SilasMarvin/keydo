//! A picker over the lines of the project's files that match a regex, searched again as the query
//! changes, with a preview of the selected line.
//!
//! Add [`LiveGrepPlugin`] with `add_plugin(LiveGrepPlugin::new())`, along with
//! `keydo_core_actions::CoreActionsPlugin`, and bind [`OpenLiveGrep`]. It opens the picker in a
//! floating pane of the terminal multiplexer and searches the files under the window's project
//! root that are not hidden or ignored by `.gitignore` and the other standard ignore files.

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
use keydo_core::action::Action;
use keydo_core::action::ClapParams;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::command::CommandExt;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::dispatch::DispatchBus;
use keydo_core::mode::Mode;
use keydo_core::multiplexer::LaunchMode;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core_actions::CoreActionsPlugin;
use keydo_core_actions::FilePosition;
use keydo_core_actions::OpenFile;
use keydo_core_actions::OpenFileArgs;
use keydo_picker::ColumnSpec;
use keydo_picker::NoOpMatcher;
use keydo_picker::OpenSelectionArgs;
use keydo_picker::OpenTarget;
use keydo_picker::PickerConfig;
use keydo_picker::PickerInjector;
use keydo_picker::PickerItem;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;
use keydo_picker::QueryChangeCallback;
use keydo_picker::preview::file::FilePreviewWidget;
use keydo_picker::preview::file::FileTarget;
use keydo_stdx::error::with_causes;
use parking_lot::Mutex;

// ── Mode ────────────────────────────────────────────────────────────────────

type GrepPicker = PickerWidget<NoOpMatcher<GrepItem>, GrepItem>;

pub struct GrepPickerMode;

impl Mode for GrepPickerMode {
    const ID: &'static str = "keydo_live_grep.live_grep";
    const TITLE: &'static str = "Live Grep";
    const DESCRIPTION: &'static str = "Live grep picker modal context.";
    type Widget = GrepPicker;
}

register_mode!(GrepPickerMode);

// ── Actions ─────────────────────────────────────────────────────────────────

pub struct OpenLiveGrep;
impl Action for OpenLiveGrep {
    const ID: &'static str = "keydo_live_grep.open_live_grep";
    const TITLE: &'static str = "Open Live Grep";
    const DESCRIPTION: &'static str = "Search the text of the project's files.";
    const CATEGORY: &'static str = "Live Grep";
    type Params = ();
    type Target = keydo_core::action::PluginTarget<LiveGrepPlugin>;
}
register_action!(OpenLiveGrep, LiveGrepPlugin::open);

pub struct ShowLiveGrep;
impl Action for ShowLiveGrep {
    const ID: &'static str = "keydo_live_grep.show_live_grep";
    const TITLE: &'static str = "Show Live Grep";
    const DESCRIPTION: &'static str = "Show the live grep in the current window.";
    const CATEGORY: &'static str = "Live Grep";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = keydo_core::action::PluginTarget<LiveGrepPlugin>;
}
register_action!(ShowLiveGrep, LiveGrepPlugin::show);

pub struct OpenSelectedGrepMatch;
impl Action for OpenSelectedGrepMatch {
    const ID: &'static str = "keydo_live_grep.open_selected_grep_match";
    const TITLE: &'static str = "Open Selected Grep Match";
    const DESCRIPTION: &'static str =
        "Open the selected match in the current window or a new pane.";
    const CATEGORY: &'static str = "Live Grep";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<OpenSelectionArgs>;
    type Target = WidgetTarget<GrepPicker>;
}
register_action!(OpenSelectedGrepMatch, in GrepPickerMode, open_selected);

pub struct CancelLiveGrep;
impl Action for CancelLiveGrep {
    const ID: &'static str = "keydo_live_grep.cancel_live_grep";
    const TITLE: &'static str = "Cancel Live Grep";
    const DESCRIPTION: &'static str = "Close the live grep.";
    const CATEGORY: &'static str = "Live Grep";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<GrepPicker>;
}
register_action!(
    CancelLiveGrep,
    in GrepPickerMode,
    GrepPicker::cancel
);

pub struct NextGrepMatchItem;
impl Action for NextGrepMatchItem {
    const ID: &'static str = "keydo_live_grep.next_grep_match_item";
    const TITLE: &'static str = "Next Grep Match Item";
    const DESCRIPTION: &'static str = "Move to the next match in the list.";
    const CATEGORY: &'static str = "Live Grep";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<GrepPicker>;
}
register_action!(
    NextGrepMatchItem,
    in GrepPickerMode,
    GrepPicker::select_next
);

pub struct PrevGrepMatchItem;
impl Action for PrevGrepMatchItem {
    const ID: &'static str = "keydo_live_grep.prev_grep_match_item";
    const TITLE: &'static str = "Previous Grep Match Item";
    const DESCRIPTION: &'static str = "Move to the previous match in the list.";
    const CATEGORY: &'static str = "Live Grep";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<GrepPicker>;
}
register_action!(
    PrevGrepMatchItem,
    in GrepPickerMode,
    GrepPicker::select_prev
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
                            format!("Invalid regex: {}", with_causes(&e)),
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
                                tracing::debug!("walk error: {}", with_causes(&e));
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
            .expect("Could not spawn grep thread");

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

    fn open(&mut self, _: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        let mut command = std::process::Command::new("kdc");
        command.arg("--action").arg(ShowLiveGrep::ID);
        command.add_server_arg(ctx.read_only());
        command.add_origin_window_arg(ctx.read_only());
        command.run_in_pane(ctx.read_only(), LaunchMode::Float)?;
        Ok(())
    }

    fn show(&mut self, _: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        let root = ctx.origin_root().to_path_buf();
        let dispatch = ctx.dispatch().clone();

        let preview = FilePreviewWidget::new(
            Box::new(|item: &GrepItem| {
                FileTarget::new(item.path.clone(), Some((item.line_num as usize).saturating_sub(1)))
            }),
            ctx.read_only(),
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

        let (widget, _injector): (GrepPicker, _) =
            PickerWidget::new(config, None, Some(on_query_change), dispatch.clone());

        widget.open::<GrepPickerMode>(ctx);
        Ok(())
    }
}

impl Plugin for LiveGrepPlugin {
    type Requires = (CoreActionsPlugin,);

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        let layer = registrar.default_keys();
        let open = |target| OpenSelectionArgs { target };
        layer
            .bind::<GrepPickerMode>()
            .action_with::<OpenSelectedGrepMatch>(open(OpenTarget::Current))
            .keys("Enter");
        layer
            .bind::<GrepPickerMode>()
            .action_with::<OpenSelectedGrepMatch>(open(OpenTarget::NewPane))
            .keys("Ctrl+v");
        layer.bind::<GrepPickerMode>().action::<CancelLiveGrep>().keys("Esc");
        layer.bind::<GrepPickerMode>().action::<NextGrepMatchItem>().keys("Down");
        layer.bind::<GrepPickerMode>().action::<PrevGrepMatchItem>().keys("Up");
        Ok(())
    }
}

fn open_selected(
    picker: &mut GrepPicker,
    params: &ClapParams<OpenSelectionArgs>,
    ctx: &mut CtxMut<'_, Of<GrepPicker>>,
) -> anyhow::Result<WidgetActionOutcome<GrepPicker>> {
    if let Some(item) = picker.selected_item() {
        match params.target {
            OpenTarget::Current => {
                let path =
                    std::path::absolute(&item.path).context("Could not resolve absolute path")?;
                let position = FilePosition {
                    line: item.line_num as usize,
                    column: Some(item.col_num as usize),
                };
                ctx.dispatch_action_in::<OpenFile>(
                    ctx.origin().window_id,
                    OpenFileArgs { path, position: Some(position) },
                );
            }
            OpenTarget::NewPane => {
                let mut command = std::process::Command::new("kdc");
                command.add_server_arg(ctx.read_only());
                let mut file_arg = item.path.as_os_str().to_os_string();
                file_arg.push(format!(":{}:{}", item.line_num, item.col_num));
                command.arg(file_arg);
                command.run_in_pane(ctx.in_window(), LaunchMode::NewPane)?;
            }
        }
    }

    picker.close();
    ctx.remove();
    Ok(WidgetActionOutcome::done())
}
