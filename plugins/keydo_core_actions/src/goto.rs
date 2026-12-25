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
mod tests {
    use std::fs;
    use std::sync::Arc;

    use keydo_core::buffer::core::BufferSource;
    use keydo_core::config::EditorConfig;
    use keydo_core::selection::Selection;
    use keydo_core::test::engine;
    use keydo_core::test::engine::Recorder;
    use keydo_core::test::engine::Stage;
    use keydo_core::transaction::Transaction;
    use ropey::Rope;

    use super::*;

    fn memory(name: &str) -> Buffer {
        let source = BufferSource::Memory { name: name.into() };
        Buffer::from_rope_with_source(source, Rope::from_str("one two\n"), None)
    }

    /// A stage showing `b`, with `a`, `c` and `d` open.
    fn stage() -> (Stage, [BufferId; 4], Arc<Recorder>) {
        let recorder = Arc::new(Recorder::default());
        let env = engine::env(EditorConfig::default());
        let stage = Stage::new(env, memory("b"), recorder.clone());
        let [a, c, d] =
            ["a", "c", "d"].map(|name| engine::insert(stage.env().buffers(), memory(name)).id());
        let b = stage.buffer().id();
        (stage, [a, b, c, d], recorder)
    }

    fn show(stage: &mut Stage, id: BufferId) {
        let handle = stage.env().buffers().lease(id).expect("open");
        stage.handle(|ctx| activate_buffer(ctx, handle));
    }

    fn run(
        stage: &mut Stage,
        action: fn(&mut CoreActionsPlugin, &(), &mut CtxMut<'_, InWindow>) -> anyhow::Result<()>,
    ) -> Option<BufferId> {
        stage.handle(|ctx| action(&mut CoreActionsPlugin, &(), ctx)).expect("runs");
        stage.window().active_buffer_id()
    }

    fn told(recorder: &Recorder) -> Vec<String> {
        let told = recorder.take_events::<UserNotification>();
        told.into_iter().map(|notice| notice.message).collect()
    }

    fn select(stage: &mut Stage, selection: Selection) {
        stage.act(|editor: &mut Editor, _| editor.set_selection(selection));
    }

    fn cursor(stage: &mut Stage) -> usize {
        stage.act(|editor: &mut Editor, _| editor.document().selection().primary().head)
    }

    #[test]
    fn the_last_accessed_buffer_goes_back_and_forth() {
        let (mut stage, [_, b, c, d], recorder) = stage();
        assert_eq!(run(&mut stage, goto_last_accessed), Some(b));
        assert_eq!(told(&recorder), ["No other buffer has been shown"]);

        show(&mut stage, c);
        show(&mut stage, d);

        assert_eq!(run(&mut stage, goto_last_accessed), Some(c));
        assert_eq!(run(&mut stage, goto_last_accessed), Some(d));
    }

    #[test]
    fn a_buffer_shown_again_opens_where_it_was_left() {
        let (mut stage, [_, b, c, _], _) = stage();
        select(&mut stage, Selection::point(4));
        show(&mut stage, c);
        assert_eq!(cursor(&mut stage), 0);

        assert_eq!(run(&mut stage, goto_last_accessed), Some(b));

        assert_eq!(cursor(&mut stage), 4);
    }

    #[test]
    fn a_buffer_cut_short_as_it_is_left_opens_at_its_end() {
        let (mut stage, [_, b, c, _], _) = stage();
        select(&mut stage, Selection::single(6, 7));
        let shown = stage.env().buffers().get(b).expect("open");
        let next = stage.env().buffers().lease(c).expect("open");

        stage.handle(|ctx| {
            let mut buffer = shown.write();
            let change = Transaction::change(buffer.rope(), [(1, 8, None)].into_iter());
            let epoch = buffer.history().mutation_epoch();
            buffer.apply(change.changes(), epoch, ctx.runtime().languages()).expect("applies");
            drop(buffer);
            activate_buffer(ctx, next);
        });
        run(&mut stage, goto_last_accessed);

        assert_eq!(stage.window().active_buffer_id(), Some(b));
        assert_eq!(cursor(&mut stage), 1);
    }

    #[test]
    fn a_buffer_shown_at_a_place_past_its_end_opens() {
        let (mut stage, [a, b, c, _], _) = stage();
        for (id, selection) in [(a, Selection::single(90, 99)), (c, Selection::point(99))] {
            let handle = stage.env().buffers().lease(id).expect("open");
            stage.handle(|ctx| ctx.set_active_buffer_with_selection(handle, selection));
            show(&mut stage, b);
            show(&mut stage, id);
            stage.type_text("x");
        }
    }

    #[test]
    fn the_last_edited_buffer_is_the_other_one_a_window_edited() {
        let (mut stage, [_, b, c, d], recorder) = stage();
        assert_eq!(run(&mut stage, goto_last_edited), Some(b));
        assert_eq!(told(&recorder), ["No other buffer has been edited"]);

        stage.type_text("x");
        show(&mut stage, c);
        {
            let reloaded = stage.env().buffers().get(d).expect("open");
            let mut reloaded = reloaded.write();
            let change = [(0, 0, Some("x".into()))];
            let change = Transaction::change(reloaded.rope(), change.into_iter());
            let epoch = reloaded.history().mutation_epoch();
            let configured = stage.env().live_config().load();
            let languages = configured.runtime.languages();
            reloaded.apply(change.changes(), epoch, languages).expect("applies");
        }

        assert_eq!(run(&mut stage, goto_last_edited), Some(b));
        assert_eq!(run(&mut stage, goto_last_edited), Some(b), "no other");
    }

    #[test]
    fn next_and_previous_follow_the_list_and_go_around() {
        let (mut stage, [a, b, c, d], _) = stage();
        for expected in [c, d, a, b] {
            assert_eq!(run(&mut stage, goto_next), Some(expected));
        }
        for expected in [a, d, c, b] {
            assert_eq!(run(&mut stage, goto_prev), Some(expected));
        }
    }

    #[test]
    fn a_count_steps_that_far() {
        let [a, b, c] = [10, 20, 30].map(BufferId::new);
        let ids = [a, b, c];
        let step = |shown, direction, count| stepped(&ids, shown, direction, count);

        assert_eq!(step(Some(a), Direction::Forward, 2), Some(c));
        assert_eq!(step(Some(a), Direction::Forward, 7), Some(b));
        assert_eq!(step(Some(a), Direction::Backward, 2), Some(b));
        assert_eq!(step(Some(a), Direction::Backward, 3), Some(a));
        assert_eq!(step(None, Direction::Forward, 1), Some(a), "from a buffer not listed");
        assert_eq!(step(None, Direction::Backward, 1), Some(c));
        assert_eq!(stepped(&[], None, Direction::Forward, 1), None);
    }

    #[test]
    fn a_path_from_the_home_directory_is_found() {
        let dir = tempfile::tempdir().expect("a directory");
        let file = dir.path().canonicalize().expect("a path").join("a.rs");
        fs::write(&file, "").expect("written");
        // Nothing is written to the real home, so the path climbs out of it.
        let home = expand_tilde(Path::new("~")).canonicalize().expect("a home");
        let up = "/..".repeat(home.components().count() - 1);

        let found = file_in(&[dir.path().to_path_buf()], &format!("~{up}{}", file.display()));

        let found = found.expect("found").canonicalize().expect("a path");
        assert_eq!(found, file);
    }

    #[test]
    fn a_parent_of_a_symlink_is_the_one_it_leads_to() {
        let dir = tempfile::tempdir().expect("a directory");
        fs::create_dir_all(dir.path().join("real/sub")).expect("made");
        std::os::unix::fs::symlink("real/sub", dir.path().join("link")).expect("linked");
        for file in ["a.rs", "real/a.rs"] {
            fs::write(dir.path().join(file), file).expect("written");
        }

        let found = file_in(&[dir.path().to_path_buf()], "link/../a.rs").expect("found");

        assert_eq!(fs::read_to_string(found).expect("read"), "real/a.rs");
    }

    #[test]
    fn only_so_much_of_a_long_line_or_selection_is_read() {
        let recorder = Arc::new(Recorder::default());
        let env = engine::env(EditorConfig::default());
        let source = BufferSource::Memory { name: "long".into() };
        let text = Rope::from_str(&"x".repeat(5000));
        let buffer = Buffer::from_rope_with_source(source, text, None);
        let mut stage = Stage::new(env, buffer, recorder.clone());

        select(&mut stage, Selection::point(2500));
        run(&mut stage, goto_file);
        let read = "x".repeat(2 * LOOKAROUND);
        assert_eq!(told(&recorder), [format!("`{read}` is not a file")]);

        let long = [Range::new(0, 2000), Range::new(2500, 4500)].into_iter().collect();
        select(&mut stage, Selection::new(long, 0));
        run(&mut stage, goto_file);
        assert_eq!(told(&recorder), ["No path under the cursor"]);
    }

    #[test]
    fn a_message_names_the_path_without_its_position() {
        for (text, path) in [
            ("src/no.rs:12:5", "src/no.rs"),
            ("no.md#L12", "no.md"),
            ("no.ts(12,5", "no.ts"),
            ("c#/no.cs:3", "c#/no.cs"),
            ("é:x", "é:x"),
        ] {
            assert_eq!(path_part(text), path);
        }
    }

    #[test]
    fn a_cursor_on_a_character_of_several_chars_reads_the_path_around_it() {
        let dir = tempfile::tempdir().expect("a directory");
        for file in ["a.rs", "e\u{301}.rs"] {
            fs::write(dir.path().join(file), "text").expect("written");
        }
        let shown = dir.path().join("shown.txt");
        fs::write(&shown, "a.rs e\u{301}.rs\n").expect("written");
        let buffer = Buffer::builder().from_file(shown).build().expect("built");
        let recorder = Arc::new(Recorder::default());
        let mut stage = Stage::new(engine::env(EditorConfig::default()), buffer, recorder.clone());

        let cursors = [Range::new(0, 1), Range::new(5, 7)].into_iter().collect();
        select(&mut stage, Selection::new(cursors, 0));
        run(&mut stage, goto_file);

        assert_eq!(told(&recorder), Vec::<String>::new());
        assert_eq!(listed_buffers(stage.env().buffers().values(), dir.path()).len(), 3);
    }

    /// The path, with any line and column, that `|` in `line` finds, given a directory holding a
    /// few files.
    fn found(line: &str) -> Option<String> {
        let dir = tempfile::tempdir().expect("a directory");
        for file in ["a.rs", "src/b.rs", "app/[slug]/page.tsx", "it's.md", "a b.md", "a.rs(1)"] {
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().expect("a parent")).expect("made");
            fs::write(path, "").expect("written");
        }
        let line = line.replace("DIR", dir.path().to_str().expect("a name"));
        let at = line.chars().position(|ch| ch == '|').expect("a cursor");
        let text: Vec<char> = line.replacen('|', "", 1).chars().collect();
        let dirs = [dir.path().join("src"), dir.path().to_path_buf()];
        let file = file_named(&paths_at(&text, at), &dirs)?;
        let path = file.path.strip_prefix(dir.path()).expect("inside").display();
        Some(match file.position {
            Some(at) => format!("{path}:{}:{}", at.line, at.column.unwrap_or(1)),
            None => path.to_string(),
        })
    }

    #[test]
    fn a_path_is_found_around_the_cursor() {
        let at = |path: &str| Some(path.to_string());

        assert_eq!(found("see a|.rs here"), at("a.rs"));
        assert_eq!(found("see a.rs| here"), at("a.rs"), "just after it");
        assert_eq!(found("include |\"src/b.rs\""), at("src/b.rs"), "on its quote");
        assert_eq!(found("see |b.rs."), at("src/b.rs"), "beside the file, with a full stop");
        assert_eq!(found("[text](src/|b.rs)"), at("src/b.rs"));
        assert_eq!(found("(a|.rs, src/b.rs)"), at("a.rs"));
        assert_eq!(found("app/[sl|ug]/page.tsx"), at("app/[slug]/page.tsx"));
        assert_eq!(found("  --> src/|b.rs:12:5"), at("src/b.rs:12:5"));
        assert_eq!(found("|a.rs:3: error"), at("a.rs:3:1"));
        assert_eq!(found("no|thing.rs"), None);
        assert_eq!(found("sr|c"), None, "a directory");
        assert_eq!(found("|"), None);
        assert_eq!(found("it|'s.md"), at("it's.md"));
        assert_eq!(found("(app/[sl|ug]/page.tsx)"), at("app/[slug]/page.tsx"));
        assert_eq!(found("<a href=https://a.b/c>a|.rs</a>"), at("a.rs"), "after a link");
        assert_eq!(found("file:etc/ho|sts"), None, "not `/etc/hosts`");
        assert_eq!(found("“a|.rs”"), at("a.rs"));
        assert_eq!(found("../src/../a|.rs"), at("a.rs"), "without the `..`");
    }

    #[test]
    fn a_path_is_found_with_the_place_after_it() {
        let at = |path: &str| Some(path.to_string());

        assert_eq!(found("src/|b.rs:12:fn main() {"), at("src/b.rs:12:1"), "grep");
        assert_eq!(found("src/|b.rs:12:5:error"), at("src/b.rs:12:5"));
        assert_eq!(found("src/|b.rs:12-20"), at("src/b.rs:12:1"));
        assert_eq!(found("src/|b.rs(12,5): error"), at("src/b.rs:12:5"), "tsc");
        assert_eq!(found("src/b.rs(12,|5): error"), at("src/b.rs:12:5"));
        assert_eq!(found("src/|b.rs#L12"), at("src/b.rs:12:1"));
        assert_eq!(found("a|.rs(1):3"), at("a.rs(1):3:1"), "not `a.rs`");
        assert_eq!(found("[text](src/|b.rs#heading)"), at("src/b.rs"));
        assert_eq!(found("src/|b.rs::test_a - failed"), at("src/b.rs"), "pytest");
        assert_eq!(found("at file://DIR/src/|b.rs:12:5"), at("src/b.rs:12:5"), "node");
        assert_eq!(found("(file://DIR/a%20|b.md)"), at("a b.md"));
        assert_eq!(found("file://DIR/src/|b.rs#L12"), at("src/b.rs:12:1"));
    }

    #[test]
    fn the_path_under_the_cursor_wins_over_one_before_it() {
        let at = |path: &str| Some(path.to_string());

        assert_eq!(found("a.rs:12:include(\"src/|b.rs\")"), at("src/b.rs"));
        assert_eq!(found("a.rs:12:in|clude(\"src/b.rs\")"), at("a.rs:12:1"));
        assert_eq!(found("[a.rs:12](src/|b.rs#L3)"), at("src/b.rs:3:1"));
        assert_eq!(found("a.rs:12,b|.rs:13"), at("src/b.rs:13:1"));
        assert_eq!(found("src/|b.rs(12,5):error"), at("src/b.rs:12:5"));
        assert_eq!(found("a.rs#2-|setup"), at("a.rs"), "a heading");
    }

    #[test]
    fn the_end_of_another_path_or_url_is_not_a_path() {
        for line in [
            "http://localhost/etc/ho|sts",
            "${PREFIX}DIR/a|.rs",
            "$(brew --prefix)DIR/a|.rs",
            "https://a.b/c(d)DIR/a|.rs",
            "https://a.b/c?path=a|.rs",
        ] {
            assert_eq!(found(line), None, "{line}");
        }
        assert_eq!(found("[a|.rs](https://a.b/c)"), Some("a.rs".into()));
        assert_eq!(found(">DIR/a|.rs"), Some("a.rs".into()), "redirected to");
    }

    #[test]
    fn each_of_several_selections_and_cursors_is_opened_or_told_of() {
        let dir = tempfile::tempdir().expect("a directory");
        let shown = dir.path().join("shown.txt");
        fs::write(&shown, "a.txt bin nope b.txt c.txt = [t](no.md)\n").expect("written");
        fs::write(dir.path().join("bin"), [0, 1, 2, 0, 255, 0]).expect("written");
        for file in ["a.txt", "b.txt", "c.txt"] {
            fs::write(dir.path().join(file), "text").expect("written");
        }
        let buffer = Buffer::builder().from_file(shown).build().expect("built");
        let recorder = Arc::new(Recorder::default());
        let mut stage = Stage::new(engine::env(EditorConfig::default()), buffer, recorder.clone());

        let ranges = [(0, 5), (6, 9), (10, 14), (15, 20), (23, 23), (27, 27), (36, 36)];
        let ranges = ranges.map(|(from, to)| Range::new(from, to)).into_iter().collect();
        select(&mut stage, Selection::new(ranges, 0));
        run(&mut stage, goto_file);

        let root = dir.path();
        let open: Vec<String> = listed_buffers(stage.env().buffers().values(), root)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(open, ["a.txt", "b.txt", "c.txt", "shown.txt"]);
        let told = told(&recorder);
        assert_eq!(told.len(), 3, "{told:?}");
        assert!(told[0].contains("binary"), "{told:?}");
        assert_eq!(told[1..], ["`nope` is not a file", "`no.md` is not a file"]);
    }

    #[test]
    fn a_selection_inside_a_path_finds_the_whole() {
        let dir = tempfile::tempdir().expect("a directory");
        fs::create_dir(dir.path().join("src")).expect("made");
        fs::write(dir.path().join("src/a.rs"), "text").expect("written");
        let shown = dir.path().join("shown.txt");
        fs::write(&shown, "see src/a.rs\n").expect("written");
        let buffer = Buffer::builder().from_file(shown).build().expect("built");
        let env = engine::env(EditorConfig::default());
        let mut stage = Stage::new(env, buffer, Arc::new(Recorder::default()));

        select(&mut stage, Selection::single(4, 7));
        let opened = run(&mut stage, goto_file).expect("a buffer");

        let opened = stage.env().buffers().get(opened).expect("open");
        assert_eq!(opened.read().rope().to_string(), "text");
    }

    #[test]
    fn selected_text_is_the_path_spaces_and_all() {
        let dir = tempfile::tempdir().expect("a directory");
        fs::write(dir.path().join("a b.txt"), "text").expect("written");
        let shown = dir.path().join("shown.txt");
        fs::write(&shown, "a b.txt nope\n").expect("written");
        let buffer = Buffer::builder().from_file(shown).build().expect("built");
        let recorder = Arc::new(Recorder::default());
        let env = engine::env(EditorConfig::default());
        let mut stage = Stage::new(env, buffer, recorder.clone());
        let shown = stage.buffer().id();

        select(&mut stage, Selection::point(9));
        assert_eq!(run(&mut stage, goto_file), Some(shown));
        assert_eq!(told(&recorder), ["`nope` is not a file"]);

        select(&mut stage, Selection::single(2, 5));
        let part = run(&mut stage, goto_file);
        assert_eq!(part, Some(shown), "`b.txt` is not a file either");
        assert_eq!(told(&recorder), ["`b.t` is not a file"]);

        select(&mut stage, Selection::single(0, 7));
        let opened = run(&mut stage, goto_file).expect("a buffer");
        let opened = stage.env().buffers().get(opened).expect("open");
        assert_eq!(opened.read().rope().to_string(), "text");
    }
}
