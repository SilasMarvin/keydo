//! A picker preview that renders a syntax-highlighted unified diff of a working file
//! against the current diff base — a two-column (old | new) gutter, `±` markers, and
//! per-row background tint, with real syntax highlighting on both sides.
//!
//! The diff (both sides parsed and highlighted via the shared `highlight_lines` seam) is
//! computed on a worker thread; the render path only paints prepared rows. Generic over
//! the picker item via a `T -> Option<DiffTarget>` closure.

use std::mem;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::Sender;

use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::CtxScope;
use keydo_core::context::InWindow;
use keydo_core::live_config::LiveConfig;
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
use keydo_core::theme::scope;
use keydo_core::tui::widget::document::highlight::highlight_lines;
use keydo_picker::PickerItem;
use keydo_picker::PickerRefresher;
use keydo_picker::PreviewWidget;
use parking_lot::Mutex;
use ropey::Rope;

use crate::diff::DEFAULT_CONTEXT;
use crate::diff::DiffBase;
use crate::diff::DiffRegion;
use crate::diff::FileDiff;
use crate::diff::RowKind;
use crate::diff::file_diff;

/// What to diff: a working file against a base, optionally scoped to the region around a
/// single hunk (its 0-based new-side start line — the hunks picker sets this).
#[derive(Clone)]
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
    /// The [`keydo_core::live_config::ConfigSnapshot::revision`] it was highlighted at.
    revision: u64,
}

enum PreviewState {
    Idle,
    NoMatches,
    Loading(u64),
    Ready(Prepared),
    /// Drawn while the same diff is prepared again for a newer config.
    Restyling {
        generation: u64,
        prepared: Prepared,
    },
    /// No changes, binary, or an unresolvable base.
    Empty,
}

struct PreviewResult {
    generation: u64,
    prepared: Option<Prepared>,
}

#[derive(Default)]
struct Shared {
    current_generation: u64,
    latest: Option<PreviewResult>,
    /// Refreshes the picker once there is a result to apply.
    refresh: Option<PickerRefresher>,
}

struct Request {
    target: DiffTarget,
    generation: u64,
}

fn worker_loop(
    rx: Receiver<Request>,
    generation: Arc<AtomicU64>,
    shared: Arc<Mutex<Shared>>,
    live_config: LiveConfig,
) {
    while let Ok(mut request) = rx.recv() {
        // Drain to the most recent request; earlier selections are stale.
        while let Ok(next) = rx.try_recv() {
            request = next;
        }
        if generation.load(Ordering::Relaxed) != request.generation {
            continue;
        }
        let result = loop {
            let snapshot = live_config.load();
            let result = load(
                request.target.clone(),
                request.generation,
                &snapshot.runtime,
                snapshot.revision,
            );
            // A theme switch while highlighting leaves some rows resolved against the old scopes.
            let stale = live_config.load().revision != snapshot.revision;
            if !stale || generation.load(Ordering::Relaxed) != request.generation {
                break result;
            }
        };
        if generation.load(Ordering::Relaxed) != result.generation {
            continue;
        }
        let refresh = {
            let mut shared = shared.lock();
            if result.generation != shared.current_generation {
                continue;
            }
            shared.latest = Some(result);
            shared.refresh.clone()
        };
        if let Some(refresh) = refresh {
            refresh.refresh();
        }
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

fn load(
    target: DiffTarget,
    generation: u64,
    runtime: &GlobalRuntime,
    revision: u64,
) -> PreviewResult {
    let empty = |generation| PreviewResult { generation, prepared: None };

    // A missing/unreadable worktree file (e.g. a deletion) reads as empty ⇒ the base
    // shows as an all-removed diff.
    let new_text = std::fs::read_to_string(&target.path).unwrap_or_default();

    let Some(diff) = file_diff(&target.path, &new_text, &target.base, DEFAULT_CONTEXT) else {
        return empty(generation); // outside a repo, binary base, or unresolvable
    };
    let FileDiff { old: old_text, new: new_norm, regions } = diff;
    if regions.is_empty() {
        return empty(generation);
    }
    let regions = match target.focus.and_then(|focus| pick_region(&regions, focus)) {
        Some(region) => vec![region],
        None => regions,
    };

    // Highlight both sides against their own full parse, so each line is correct.
    let loader = runtime.languages();
    let theme = runtime.theme();
    let base_style = theme.try_get(scope::UI_TEXT).unwrap_or_default();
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
            let old_rope = Rope::from_str(old);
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
    let prepared = Prepared { rows, old_width, new_width, title, revision };
    PreviewResult { generation, prepared: Some(prepared) }
}

pub struct GitDiffPreview<T: PickerItem> {
    item_to_target: ItemToTarget<T>,
    tx: Sender<Request>,
    generation: Arc<AtomicU64>,
    shared: Arc<Mutex<Shared>>,
    state: PreviewState,
    /// What the shown diff is of, to prepare again when the config changes.
    target: Option<DiffTarget>,
}

impl<T: PickerItem> GitDiffPreview<T> {
    /// Takes in what the last load finished, once it has.
    fn take_update(&mut self) {
        let generation = match self.state {
            PreviewState::Loading(generation) | PreviewState::Restyling { generation, .. } => {
                generation
            }
            _ => return,
        };
        if let Some(result) = self.shared.lock().latest.take()
            && result.generation == generation
        {
            self.state = match result {
                PreviewResult { prepared: Some(prepared), .. } if !prepared.rows.is_empty() => {
                    PreviewState::Ready(prepared)
                }
                _ => PreviewState::Empty,
            };
        }
    }

    pub fn new<S: CtxScope>(item_to_target: ItemToTarget<T>, ctx: Ctx<'_, S>) -> Self {
        let (preview, rx) = Self::detached(item_to_target);
        let generation = Arc::clone(&preview.generation);
        let shared = Arc::clone(&preview.shared);
        let live_config = ctx.live_config().clone();
        std::thread::Builder::new()
            .name("keydo.git-diff-preview".into())
            .spawn(move || worker_loop(rx, generation, shared, live_config))
            .expect("failed to spawn git diff preview worker");
        preview
    }

    /// The preview, and the requests it sends a worker.
    fn detached(item_to_target: ItemToTarget<T>) -> (Self, Receiver<Request>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let preview = Self {
            item_to_target,
            tx,
            generation: Arc::new(AtomicU64::new(0)),
            shared,
            state: PreviewState::Idle,
            target: None,
        };
        (preview, rx)
    }

    /// Asks the worker for `target`'s diff, returning the generation it will answer with.
    fn request(&mut self, target: DiffTarget) -> u64 {
        let next = self.generation.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        {
            let mut shared = self.shared.lock();
            shared.current_generation = next;
            shared.latest = None;
        }
        self.tx.send(Request { target: target.clone(), generation: next }).ok();
        self.target = Some(target);
        next
    }
}

impl<T: PickerItem> PreviewWidget<T> for GitDiffPreview<T> {
    fn bind_refresher(&mut self, refresh: PickerRefresher) {
        self.shared.lock().refresh = Some(refresh);
    }

    fn update_selected_item(&mut self, item: Option<T>, query: &str) {
        match item.and_then(|item| (self.item_to_target)(&item)) {
            Some(target) => {
                let next = self.request(target);
                self.state = PreviewState::Loading(next);
            }
            None => {
                self.target = None;
                self.state =
                    if query.is_empty() { PreviewState::Idle } else { PreviewState::NoMatches };
            }
        }
    }

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, InWindow>) {
        let title = match &self.state {
            PreviewState::Ready(prepared) | PreviewState::Restyling { prepared, .. } => {
                prepared.title.as_str()
            }
            _ => "Diff",
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(ctx.runtime().theme().get(scope::UI_BORDER))
            .title_style(ctx.runtime().theme().heading())
            .title(title.to_string());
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
            PreviewState::Ready(prepared) | PreviewState::Restyling { prepared, .. } => {
                self.render_diff(prepared, inner, buf, ctx);
            }
        }
    }

    fn settle(&mut self, _area: Option<Rect>, ctx: &mut CtxMut<'_, InWindow>) {
        self.take_update();
        let revision = ctx.config_revision();
        self.state = match mem::replace(&mut self.state, PreviewState::Idle) {
            PreviewState::Ready(prepared) if prepared.revision < revision => {
                match self.target.clone() {
                    Some(target) => {
                        PreviewState::Restyling { generation: self.request(target), prepared }
                    }
                    None => PreviewState::Ready(prepared),
                }
            }
            state => state,
        };
    }
}

/// A foreground color from a theme key (its fg, else bg), or a fallback.
fn key_fg(ctx: Ctx<'_, InWindow>, key: &str, fallback: Color) -> Color {
    ctx.runtime().theme().try_get(key).and_then(|style| style.fg.or(style.bg)).unwrap_or(fallback)
}

/// A background color from a theme key, or a fallback.
fn key_bg(ctx: Ctx<'_, InWindow>, key: &str, fallback: Color) -> Color {
    ctx.runtime().theme().try_get(key).and_then(|style| style.bg).unwrap_or(fallback)
}

impl<T: PickerItem> GitDiffPreview<T> {
    fn render_diff(
        &self,
        prepared: &Prepared,
        inner: Rect,
        buf: &mut Buffer,
        ctx: Ctx<'_, InWindow>,
    ) {
        let num_style = Style::new().fg(key_fg(ctx, scope::UI_LINENR, Color::DarkGray));
        let muted = Style::new().fg(key_fg(ctx, scope::UI_TEXT_MUTED, Color::DarkGray));
        let plus_bg = key_bg(ctx, scope::DIFF_PLUS_LINE, Color::Rgb(20, 48, 28));
        let minus_bg = key_bg(ctx, scope::DIFF_MINUS_LINE, Color::Rgb(48, 20, 20));
        let plus_fg = key_fg(ctx, scope::DIFF_PLUS, Color::Green);
        let minus_fg = key_fg(ctx, scope::DIFF_MINUS, Color::Red);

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

#[cfg(test)]
mod tests;
