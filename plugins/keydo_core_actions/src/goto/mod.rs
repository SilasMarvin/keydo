//! Going to another open buffer, or to the file a path in the text names.

use std::path::Path;
use std::path::PathBuf;
use std::time::Instant;

use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::buffer::core::Buffer;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::graphemes::next_grapheme_boundary;
use keydo_core::movement::Direction;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::register_action;
use keydo_core::selection::Range;
use keydo_core::tui::widget::editor::Editor;
use keydo_stdx::error::with_causes;
use keydo_stdx::path::expand_tilde;
use keydo_stdx::path::normalize;
use keydo_types::BufferId;
use url::Url;

use crate::CoreActionsPlugin;
use crate::FilePosition;
use crate::OpenFileArgs;
use crate::buffers::activate_buffer;
use crate::buffers::listed_buffers;
use crate::buffers::open_at;

/// How far from the cursor a path is looked for, and the longest one a selection holds, in chars.
const LOOKAROUND: usize = 1000;

pub struct GotoLastAccessedBuffer;

impl Action for GotoLastAccessedBuffer {
    const ID: &'static str = "keydo_core_actions.goto_last_accessed_buffer";
    const TITLE: &'static str = "Go to Last Accessed Buffer";
    const DESCRIPTION: &'static str = "Show the other buffer most recently in use, in any window.";
    const CATEGORY: &'static str = "Buffers";
    type Params = ();
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(GotoLastAccessedBuffer, goto_last_accessed);

pub struct GotoLastEditedBuffer;

impl Action for GotoLastEditedBuffer {
    const ID: &'static str = "keydo_core_actions.goto_last_edited_buffer";
    const TITLE: &'static str = "Go to Last Edited Buffer";
    const DESCRIPTION: &'static str = "Show the other buffer most recently edited, in any window.";
    const CATEGORY: &'static str = "Buffers";
    type Params = ();
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(GotoLastEditedBuffer, goto_last_edited);

pub struct GotoNextBuffer;

impl Action for GotoNextBuffer {
    const ID: &'static str = "keydo_core_actions.goto_next_buffer";
    const TITLE: &'static str = "Go to Next Buffer";
    const DESCRIPTION: &'static str =
        "Show the buffer <count> after this one, in the order of the buffer list.";
    const CATEGORY: &'static str = "Buffers";
    type Params = ();
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(GotoNextBuffer, goto_next);

pub struct GotoPrevBuffer;

impl Action for GotoPrevBuffer {
    const ID: &'static str = "keydo_core_actions.goto_prev_buffer";
    const TITLE: &'static str = "Go to Previous Buffer";
    const DESCRIPTION: &'static str =
        "Show the buffer <count> before this one, in the order of the buffer list.";
    const CATEGORY: &'static str = "Buffers";
    type Params = ();
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(GotoPrevBuffer, goto_prev);

pub struct GotoFile;

impl Action for GotoFile {
    const ID: &'static str = "keydo_core_actions.goto_file";
    const TITLE: &'static str = "Go to File";
    const DESCRIPTION: &'static str =
        "Open the file the path under the cursor names, or the path each selection holds.";
    const CATEGORY: &'static str = "Buffers";
    type Params = ();
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(GotoFile, goto_file);

fn goto_last_accessed(
    _: &mut CoreActionsPlugin,
    _: &(),
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    let latest = latest_other(ctx.read_only(), |buffer| Some(buffer.last_access()?.at));
    show_or_tell(ctx, latest, "No other buffer has been shown");
    Ok(())
}

fn goto_last_edited(
    _: &mut CoreActionsPlugin,
    _: &(),
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    let latest = latest_other(ctx.read_only(), |buffer| Some(buffer.last_edit()?.at));
    show_or_tell(ctx, latest, "No other buffer has been edited");
    Ok(())
}

/// The listed buffer, besides the one shown, for which `when` is latest.
fn latest_other(
    ctx: Ctx<'_, InWindow>,
    when: impl Fn(&Buffer) -> Option<Instant>,
) -> Option<BufferId> {
    let shown = ctx.active_buffer_id();
    listed_buffers(ctx.buffers().values(), ctx.active_root())
        .iter()
        .filter_map(|(_, buffer)| {
            let buffer = buffer.read();
            Some((when(&buffer)?, buffer.id()))
        })
        .filter(|(_, id)| Some(*id) != shown)
        .max()
        .map(|(_, id)| id)
}

fn goto_next(
    _: &mut CoreActionsPlugin,
    _: &(),
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    step(ctx, Direction::Forward);
    Ok(())
}

fn goto_prev(
    _: &mut CoreActionsPlugin,
    _: &(),
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    step(ctx, Direction::Backward);
    Ok(())
}

/// Shows the buffer the keybind's count away in the list, going around at the ends.
fn step(ctx: &mut CtxMut<'_, InWindow>, direction: Direction) {
    let count = ctx.pending_keys().count.map_or(1, |count| count.get());
    let ids: Vec<BufferId> = listed_buffers(ctx.buffers().values(), ctx.active_root())
        .iter()
        .map(|(_, buffer)| buffer.read().id())
        .collect();
    let shown = ctx.active_buffer_id();
    let has_other = ids.iter().any(|id| Some(*id) != shown);
    let to = stepped(&ids, shown, direction, count).filter(|_| has_other);
    show_or_tell(ctx, to, "No other buffer is open");
}

/// The id `count` from `shown` in `ids`. When `shown` is not among them, forward starts before the
/// first and backward after the last.
fn stepped(
    ids: &[BufferId],
    shown: Option<BufferId>,
    direction: Direction,
    count: usize,
) -> Option<BufferId> {
    let len = ids.len();
    let count = count.checked_rem(len)?;
    let at = ids.iter().position(|id| Some(*id) == shown);
    let index = match direction {
        Direction::Forward => at.unwrap_or(len - 1) + count,
        Direction::Backward => at.unwrap_or(0) + len - count,
    };
    ids.get(index % len).copied()
}

fn show_or_tell(ctx: &mut CtxMut<'_, InWindow>, id: Option<BufferId>, none: &str) {
    match id.and_then(|id| ctx.buffers().lease(id)) {
        Some(handle) => activate_buffer(ctx, handle),
        None => ctx.dispatch().dispatch_event::<UserNotification>(Notification::info(none)),
    }
}

fn goto_file(
    _: &mut CoreActionsPlugin,
    _: &(),
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    let Some((named, dirs)) = named_paths(ctx.read_only()) else { return Ok(()) };
    if named.is_empty() {
        let notice = Notification::info("No path under the cursor");
        ctx.dispatch().dispatch_event::<UserNotification>(notice);
    }
    for candidates in named {
        match file_named(&candidates, &dirs) {
            Some(file) => {
                if let Err(error) = open_at(ctx, &file) {
                    let notice = Notification::error(with_causes(&*error));
                    ctx.dispatch().dispatch_event::<UserNotification>(notice);
                }
            }
            None => {
                // The shortest reading has the least around the path.
                let text = candidates
                    .iter()
                    .min_by_key(|text| text.len())
                    .map_or("", |text| path_part(text));
                let notice = Notification::error(format!("`{text}` is not a file"));
                ctx.dispatch().dispatch_event::<UserNotification>(notice);
            }
        }
    }
    Ok(())
}

/// The ways to read each path the selections name, best first, and the directories a relative one
/// may be in: the shown file's and the workspace root.
fn named_paths(ctx: Ctx<'_, InWindow>) -> Option<(Vec<Vec<String>>, Vec<PathBuf>)> {
    let document = ctx.read_main::<Editor>()?.document();
    let buffer = document.buffer().read();
    let text = buffer.rope().slice(..);
    let ranges = document.selection().ranges();
    let selected = |range: &Range| {
        let end = if range.len() > LOOKAROUND { range.from() } else { range.to() };
        text.slice(range.from()..end).to_string().trim().to_string()
    };
    let readings = |range: &Range| -> Vec<String> {
        let is_cursor = range.to() <= next_grapheme_boundary(text, range.from());
        if !is_cursor && ranges.len() > 1 {
            return vec![selected(range)];
        }
        let cursor = range.cursor(text);
        let line = text.char_to_line(cursor);
        let start = text.line_to_char(line).max(cursor.saturating_sub(LOOKAROUND));
        let end = text.line_to_char(line + 1).min(cursor + LOOKAROUND);
        let nearby: Vec<char> = text.slice(start..end).chars().collect();
        // A motion can leave part of a path selected.
        let whole = (!is_cursor).then(|| selected(range));
        whole.into_iter().chain(paths_at(&nearby, cursor - start)).collect()
    };
    let named = ranges
        .iter()
        .map(readings)
        .map(|mut candidates| {
            candidates.retain(|text| text.contains(char::is_alphanumeric));
            candidates
        })
        .filter(|candidates| !candidates.is_empty())
        .collect();
    let beside = buffer.source().path().and_then(Path::parent).map(Path::to_path_buf);
    let dirs = beside.into_iter().chain([ctx.active_root().to_path_buf()]).collect();
    Some((named, dirs))
}

/// The ways to read a path at or beside `at`, best first. Quotes, brackets and commas can be part
/// of a name, as in `[slug].tsx`, or go around one, as in `[text](a.md)`.
fn paths_at(text: &[char], at: usize) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for ends in ["", "\"'`", "\"'`“”‘’()[]{}<>,;=|*"] {
        for run in runs_at(text, at, ends) {
            let trimmed = run
                .trim_start_matches(['(', '[', '{', '<'])
                .trim_end_matches(['.', ',', ':', ';', '!', '?', ')', ']', '}', '>']);
            for path in [&run, trimmed] {
                if !paths.iter().any(|known| known == path) {
                    paths.push(path.to_string());
                }
            }
        }
    }
    paths
}

/// The chars around `at` up to whitespace or one in `ends`. On such a char, the runs beside it.
fn runs_at(text: &[char], at: usize, ends: &str) -> Vec<String> {
    let is_in =
        |index: usize| text.get(index).is_some_and(|ch| !ch.is_whitespace() && !ends.contains(*ch));
    let beside = [Some(at + 1), at.checked_sub(1)];
    let inside = if is_in(at) { [Some(at), None] } else { beside };
    inside
        .into_iter()
        .flatten()
        .filter(|index| is_in(*index))
        .filter_map(|index| {
            let start = (0..index).rev().take_while(|at| is_in(*at)).last().unwrap_or(index);
            let end = (index..text.len()).take_while(|at| is_in(*at)).last().unwrap_or(index);
            (!is_tail(text, start)).then(|| text[start..=end].iter().collect())
        })
        .collect()
}

/// Whether what starts at `start` is the end of a longer path or a URL, as `/etc/hosts` is in
/// `${PREFIX}/etc/hosts` and `a.md` in `https://b.c/?path=a.md`.
fn is_tail(text: &[char], start: usize) -> bool {
    let is_after_bracket = start > 0 && ")]}".contains(text[start - 1]);
    let before: String = text[..start]
        .iter()
        .rev()
        .take_while(|ch| !ch.is_whitespace() && !"\"'`([{<>|".contains(**ch))
        .collect();
    (text[start] == '/' && is_after_bracket) || before.contains("//:")
}

/// The file the first of `candidates` that names one does, with the position after it. If other
/// text follows them, a candidate with nothing more in it goes first, as `b.rs` does in
/// `a.rs:12:include("b.rs")`.
fn file_named(candidates: &[String], dirs: &[PathBuf]) -> Option<OpenFileArgs> {
    let mut files = candidates.iter().filter_map(|text| existing_file(text, dirs));
    let (first, rest) = files.next()?;
    if rest.is_empty() {
        return Some(first);
    }
    let exact = files.find(|(_, rest)| rest.is_empty()).map(|(file, _)| file);
    let is_other = |file: &OpenFileArgs| file.path != first.path || file.position.is_some();
    Some(exact.filter(is_other).unwrap_or(first))
}

/// The file `text` names in the first of `dirs` that has it, with the position that follows it
/// and the text after both.
fn existing_file<'a>(text: &'a str, dirs: &[PathBuf]) -> Option<(OpenFileArgs, &'a str)> {
    if let Some(path) = file_in(dirs, text) {
        return Some((OpenFileArgs { path, position: None }, ""));
    }
    // From the end, as a name can hold one of these too.
    text.rmatch_indices([':', '#', '(']).find_map(|(at, mark)| {
        let (position, rest) = position_after(mark, &text[at + 1..])?;
        Some((OpenFileArgs { path: file_in(dirs, &text[..at])?, position }, rest))
    })
}

/// The file `text`, a path or a `file://` URL, names in the first of `dirs` that has it.
fn file_in(dirs: &[PathBuf], text: &str) -> Option<PathBuf> {
    let url = text.starts_with("file:/").then(|| Url::parse(text).ok()).flatten();
    // A fragment, as in `#L12`, can hold a position.
    if let Some(url) = url.filter(|url| url.fragment().is_none())
        && let Some(path) = url.to_file_path().ok().filter(|path| path.is_file())
    {
        return Some(path);
    }
    let path = Path::new(text);
    let expanded = expand_tilde(path);
    let found = dirs
        .iter()
        .flat_map(|dir| [dir.join(path), dir.join(&expanded)])
        .find(|path| path.is_file())?;
    // Without its `..`, unless a symlink makes that another file.
    let normal = normalize(found.clone());
    let is_same = found.canonicalize().ok() == normal.canonicalize().ok();
    Some(if is_same { normal } else { found })
}

/// Reads what follows a path and `mark`, as in `a.rs:12:text`, `a.rs:12-20`, `a.ts(12,5)`,
/// `a.rs#L12`, `a.md#heading` and `a.py::test`. `None` when no path ends at `mark`.
fn position_after<'a>(mark: &str, rest: &'a str) -> Option<(Option<FilePosition>, &'a str)> {
    let number = |text: &'a str| {
        let after = text.trim_start_matches(|ch: char| ch.is_ascii_digit());
        let number = text[..text.len() - after.len()].parse::<usize>().ok()?;
        Some((number, after))
    };
    // A heading's link can start with a number, as in `a.md#2-setup`.
    let from = if mark == "#" { rest.strip_prefix('L').unwrap_or("") } else { rest };
    let Some((line, after)) = number(from) else {
        return (match mark {
            // `c#/a.cs` is one path.
            "#" => !rest.starts_with('/'),
            ":" => rest.starts_with(':'),
            _ => false,
        })
        .then_some((None, rest));
    };
    let column = after.strip_prefix([':', ',']).and_then(number);
    let (column, after) = column.map_or((None, after), |(column, after)| (Some(column), after));
    Some((Some(FilePosition { line, column }), after))
}

/// `text` without what follows the path it starts with.
fn path_part(text: &str) -> &str {
    let mut marks = text.match_indices([':', '#', '(']).filter(|(at, _)| *at > 0);
    marks
        .find(|(at, mark)| position_after(mark, &text[at + 1..]).is_some())
        .map_or(text, |(at, _)| &text[..at])
}

#[cfg(test)]
mod tests;
