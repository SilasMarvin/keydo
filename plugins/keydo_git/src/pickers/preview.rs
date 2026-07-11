//! A picker preview that renders a syntax-highlighted unified diff of a working file
//! against the current diff base — a two-column (old | new) gutter, `±` markers, and
//! per-row background tint, with real syntax highlighting on both sides.
//!
//! The diff (both sides parsed and highlighted via the shared `highlight_lines` seam) is
//! computed on a worker thread; the render path only paints prepared rows. Generic over
//! the picker item via a `T -> Option<DiffTarget>` closure.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::Sender;

use keydo_core::context::ExecutionContext;
use keydo_core::dispatch::DispatchBus;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::Borders;
use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::syntax::Syntax;
use keydo_core::tui::widget::CurrentWidgetRenderContext;
use keydo_core::tui::widget::RenderContext;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::document::highlight::highlight_lines;
use keydo_picker::PickerItem;
use keydo_picker::PickerRefresh;
use keydo_picker::PreviewWidget;
use parking_lot::Mutex;
use ropey::Rope;

use crate::diff::DEFAULT_CONTEXT;
use crate::diff::DiffBase;
use crate::diff::DiffRegion;
use crate::diff::RowKind;
use crate::diff::file_diff;

/// What to diff: a working file against a base, optionally scoped to the region around a
/// single hunk (its 0-based new-side start line — the hunks picker sets this).
pub struct DiffTarget {
    pub path: PathBuf,
    pub base: DiffBase,
    pub focus: Option<usize>,
}

/// Maps a picker item to the file it should preview, or `None` to preview nothing.
type ItemToTarget<T> = Box<dyn Fn(&T) -> Option<DiffTarget> + Send + Sync + 'static>;

/// A render-ready diff row: either a collapsed-gap marker or a rendered line with its
/// gutter numbers, kind, and highlighted content.
enum PreparedRow {
    /// A gap between regions where unchanged context was elided.
    Separator,
    Row {
        kind: RowKind,
        old: Option<usize>,
        new: Option<usize>,
        content: Line<'static>,
    },
}

/// A fully prepared diff, ready to paint with no further git or highlight work.
struct Prepared {
    rows: Vec<PreparedRow>,
    /// Digit widths for the two gutter columns.
    old_width: usize,
    new_width: usize,
    title: String,
}

enum PreviewState {
    Idle,
    NoMatches,
    Loading(u64),
    Ready(Prepared),
    /// No changes, binary, or an unresolvable base.
    Empty,
    Error(String),
}

struct PreviewResult {
    generation: u64,
    prepared: Option<Prepared>,
    error: Option<String>,
}

struct Shared {
    current_generation: u64,
    latest: Option<PreviewResult>,
}

struct Request {
    target: DiffTarget,
    generation: u64,
}

fn worker_loop(
    rx: Receiver<Request>,
    dispatch: DispatchBus,
    generation: Arc<AtomicU64>,
    shared: Arc<Mutex<Shared>>,
    runtime: Arc<GlobalRuntime>,
) {
    while let Ok(mut request) = rx.recv() {
        // Drain to the most recent request; earlier selections are stale.
        while let Ok(next) = rx.try_recv() {
            request = next;
        }
        if generation.load(Ordering::Relaxed) != request.generation {
            continue;
        }
        let result = load(request.target, request.generation, &runtime);
        if generation.load(Ordering::Relaxed) != result.generation {
            continue;
        }
        {
            let mut shared = shared.lock();
            if result.generation != shared.current_generation {
                continue;
            }
            shared.latest = Some(result);
        }
        dispatch.dispatch_event::<PickerRefresh>(());
    }
}

/// Pick the region containing the hunk that starts at 0-based new line `focus`, falling
/// back to the first region.
fn pick_region(regions: &[DiffRegion], focus: usize) -> Option<DiffRegion> {
    regions
        .iter()
        .find(|region| region.rows.iter().any(|row| row.new_line == Some(focus + 1)))
        .or_else(|| regions.first())
        .cloned()
}

fn digits(n: usize) -> usize {
    n.to_string().len()
}

fn load(target: DiffTarget, generation: u64, runtime: &GlobalRuntime) -> PreviewResult {
    let empty = |generation| PreviewResult { generation, prepared: None, error: None };

    // A missing/unreadable worktree file (e.g. a deletion) reads as empty ⇒ the base
    // shows as an all-removed diff.
    let new_text = std::fs::read_to_string(&target.path).unwrap_or_default();
    let new_norm = new_text.replace("\r\n", "\n");

    let Some((old_text, regions)) =
        file_diff(&target.path, &new_text, &target.base, DEFAULT_CONTEXT)
    else {
        return empty(generation); // outside a repo, binary base, or unresolvable
    };
    if regions.is_empty() {
        return empty(generation);
    }
    let regions = match target.focus.and_then(|focus| pick_region(&regions, focus)) {
        Some(region) => vec![region],
        None => regions,
    };

    // Highlight both sides against their own full parse, so each line is correct.
    let loader = runtime.syntax_loader();
    let theme = runtime.theme();
    let base_style = theme.try_get("ui.text").unwrap_or_default();
    let language = loader.language_for_filename(&target.path);

    let new_rope = Rope::from_str(&new_norm);
    let new_syntax = language.and_then(|lang| Syntax::new(new_rope.slice(..), lang, loader).ok());
    let styled_new = highlight_lines(
        new_rope.slice(..),
        new_syntax.as_ref(),
        loader,
        theme,
        0..new_rope.len_lines(),
        base_style,
    );

    let styled_old = match &old_text {
        Some(old) => {
            let old_rope = Rope::from_str(&old.replace("\r\n", "\n"));
            let syntax =
                language.and_then(|lang| Syntax::new(old_rope.slice(..), lang, loader).ok());
            highlight_lines(
                old_rope.slice(..),
                syntax.as_ref(),
                loader,
                theme,
                0..old_rope.len_lines(),
                base_style,
            )
        }
        None => Vec::new(),
    };

    let mut rows = Vec::new();
    let (mut old_width, mut new_width) = (1usize, 1usize);
    for (i, region) in regions.iter().enumerate() {
        if i > 0 {
            rows.push(PreparedRow::Separator);
        }
        for row in &region.rows {
            if let Some(o) = row.old_line {
                old_width = old_width.max(digits(o));
            }
            if let Some(n) = row.new_line {
                new_width = new_width.max(digits(n));
            }
            let content = match row.kind {
                RowKind::Removed => row.old_line.and_then(|o| styled_old.get(o - 1)).cloned(),
                RowKind::Added | RowKind::Context => {
                    row.new_line.and_then(|n| styled_new.get(n - 1)).cloned()
                }
            }
            .unwrap_or_else(|| Line::from(row.text.clone()));
            rows.push(PreparedRow::Row {
                kind: row.kind,
                old: row.old_line,
                new: row.new_line,
                content,
            });
        }
    }

    let title = target
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Diff".to_string());
    PreviewResult {
        generation,
        prepared: Some(Prepared { rows, old_width, new_width, title }),
        error: None,
    }
}

pub struct GitDiffPreview<T: PickerItem> {
    item_to_target: ItemToTarget<T>,
    tx: Sender<Request>,
    generation: Arc<AtomicU64>,
    shared: Arc<Mutex<Shared>>,
    state: PreviewState,
}

impl<T: PickerItem> GitDiffPreview<T> {
    pub fn new(item_to_target: ItemToTarget<T>, ctx: &dyn ExecutionContext) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let shared = Arc::new(Mutex::new(Shared { current_generation: 0, latest: None }));
        let generation_for_worker = Arc::clone(&generation);
        let shared_for_worker = Arc::clone(&shared);
        let dispatch = ctx.dispatch().clone();
        let runtime = ctx.runtime().clone();
        std::thread::Builder::new()
            .name("keydo.git-diff-preview".into())
            .spawn(move || {
                worker_loop(rx, dispatch, generation_for_worker, shared_for_worker, runtime)
            })
            .expect("failed to spawn git diff preview worker");
        Self { item_to_target, tx, generation, shared, state: PreviewState::Idle }
    }
}

impl<T: PickerItem> PreviewWidget<T> for GitDiffPreview<T> {
    fn update_selected_item(&mut self, item: Option<T>, query: &str) {
        match item.and_then(|item| (self.item_to_target)(&item)) {
            Some(target) => {
                let next = self.generation.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
                {
                    let mut shared = self.shared.lock();
                    shared.current_generation = next;
                    shared.latest = None;
                }
                self.tx.send(Request { target, generation: next }).ok();
                self.state = PreviewState::Loading(next);
            }
            None => {
                self.state =
                    if query.is_empty() { PreviewState::Idle } else { PreviewState::NoMatches };
            }
        }
    }

    fn apply_update(&mut self, _ctx: &mut dyn ExecutionContext) {
        let generation = match self.state {
            PreviewState::Loading(generation) => generation,
            _ => return,
        };
        if let Some(result) = self.shared.lock().latest.take()
            && result.generation == generation
        {
            self.state = match result {
                PreviewResult { prepared: Some(prepared), .. } if !prepared.rows.is_empty() => {
                    PreviewState::Ready(prepared)
                }
                PreviewResult { error: Some(err), .. } => PreviewState::Error(err),
                _ => PreviewState::Empty,
            };
        }
    }
}

/// A foreground color from a theme key (its fg, else bg), or a fallback.
fn key_fg(ctx: &RenderContext, key: &str, fallback: Color) -> Color {
    ctx.runtime().theme().try_get(key).and_then(|style| style.fg.or(style.bg)).unwrap_or(fallback)
}

/// A background color from a theme key, or a fallback.
fn key_bg(ctx: &RenderContext, key: &str, fallback: Color) -> Color {
    ctx.runtime().theme().try_get(key).and_then(|style| style.bg).unwrap_or(fallback)
}

impl<T: PickerItem> GitDiffPreview<T> {
    fn render_diff(&self, prepared: &Prepared, inner: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        let num_style = Style::new().fg(key_fg(ctx, "ui.linenr", Color::DarkGray));
        let muted = Style::new().fg(key_fg(ctx, "ui.text.muted", Color::DarkGray));
        let plus_bg = key_bg(ctx, "diff.plus", Color::Rgb(20, 48, 28));
        let minus_bg = key_bg(ctx, "diff.minus", Color::Rgb(48, 20, 20));
        let plus_fg = key_fg(ctx, "diff.plus", Color::Green);
        let minus_fg = key_fg(ctx, "diff.minus", Color::Red);

        let (ow, nw) = (prepared.old_width, prepared.new_width);
        let gutter = ow + 1 + nw + 1; // two right-aligned columns, each followed by a space
        let marker_x = inner.x + gutter as u16;
        let content_x = marker_x + 2; // marker glyph + a space
        if content_x >= inner.right() {
            return;
        }
        let content_w = inner.right() - content_x;

        for (i, row) in prepared.rows.iter().enumerate() {
            if i as u16 >= inner.height {
                break;
            }
            let y = inner.y + i as u16;
            let (kind, old, new, content) = match row {
                PreparedRow::Separator => {
                    buf.set_stringn(inner.x, y, "⋯", inner.width as usize, muted);
                    continue;
                }
                PreparedRow::Row { kind, old, new, content } => (kind, old, new, content),
            };

            // Tint the marker + content area (never the number gutter) so syntax
            // foregrounds compose over the diff background.
            if let Some(bg) = match kind {
                RowKind::Added => Some(plus_bg),
                RowKind::Removed => Some(minus_bg),
                RowKind::Context => None,
            } {
                let rect = Rect { x: marker_x, y, width: inner.right() - marker_x, height: 1 };
                buf.set_style(rect, Style::new().bg(bg));
            }

            if let Some(o) = old {
                buf.set_stringn(inner.x, y, format!("{o:>ow$}"), ow, num_style);
            }
            if let Some(n) = new {
                buf.set_stringn(inner.x + ow as u16 + 1, y, format!("{n:>nw$}"), nw, num_style);
            }
            let (marker, marker_fg) = match kind {
                RowKind::Added => ("+", plus_fg),
                RowKind::Removed => ("-", minus_fg),
                RowKind::Context => (" ", Color::DarkGray),
            };
            buf.set_stringn(marker_x, y, marker, 1, Style::new().fg(marker_fg));
            buf.set_line(content_x, y, content, content_w);
        }
    }
}

impl<T: PickerItem> Renderable for GitDiffPreview<T> {
    fn render(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        ctx: &RenderContext,
        _current_widget_context: CurrentWidgetRenderContext,
    ) {
        let title = match &self.state {
            PreviewState::Ready(prepared) => prepared.title.as_str(),
            _ => "Diff",
        };
        let block = Block::default().borders(Borders::ALL).title(title.to_string());
        let inner = block.inner(area);
        block.render(area, buf);

        match &self.state {
            PreviewState::Idle => {
                Paragraph::new("No selection.").render(inner, buf);
            }
            PreviewState::NoMatches => {
                Paragraph::new("No matches.").render(inner, buf);
            }
            // Render nothing while loading to avoid flicker between selections.
            PreviewState::Loading(_) => {}
            PreviewState::Empty => {
                Paragraph::new("No changes.").render(inner, buf);
            }
            PreviewState::Error(message) => {
                Paragraph::new(message.as_str()).render(inner, buf);
            }
            PreviewState::Ready(prepared) => {
                self.render_diff(prepared, inner, buf, ctx);
            }
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
