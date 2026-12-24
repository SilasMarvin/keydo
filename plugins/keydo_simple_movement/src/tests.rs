//! Presses the default keys in a window and reads back its text, selection and screen.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::Once;

use keydo_clipboard::ClipboardCache;
use keydo_clipboard::ClipboardProvider;
use keydo_clipboard::ClipboardTarget;
use keydo_core::buffer::core::Buffer;
use keydo_core::config::EditorConfig;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::test::engine;
use keydo_core::test::engine::Recorder;
use keydo_core::test::engine::Stage;
use keydo_core::theme::ui;
use keydo_core::tui::widget::editor::Editor;
use keydo_core_actions::SaveAs;
use ropey::Rope;

use super::SimpleMovementFactory;
use super::SimpleMovementPlugin;
use super::install_default_keymap;

struct Window {
    stage: Stage,
    recorder: Arc<Recorder>,
}

/// A window over the text of `marked`, which marks its selection as [`Window::state`] does.
fn window(marked: &str) -> Window {
    window_with(marked, EditorConfig::default())
}

fn window_with(marked: &str, editor: EditorConfig) -> Window {
    // The real clipboard is the user's. With no provider, a paste reads what was last copied here.
    static NO_CLIPBOARD: Once = Once::new();
    NO_CLIPBOARD.call_once(|| keydo_clipboard::configure_provider(ClipboardProvider::None));

    let (mut text, mut anchor, mut head) = (String::new(), None, None);
    for ch in marked.chars() {
        let at = text.chars().count();
        match ch {
            '[' => anchor = Some(at),
            '|' => head = Some(at),
            ch => text.push(ch),
        }
    }
    let head = head.expect("a cursor");

    let mut keymaps = KeymapRegistry::new();
    install_default_keymap(engine::default_keys::<SimpleMovementPlugin>(&mut keymaps));
    let env = engine::env_with_movement(editor, Arc::new(SimpleMovementFactory), keymaps);
    let buffer = Buffer::builder().from_rope("shown", Rope::from(text)).build().expect("a buffer");
    let recorder = Arc::new(Recorder::default());
    let mut stage = Stage::new(env, buffer, recorder.clone());
    let selection = Selection::single(anchor.unwrap_or(head), head);
    stage.act(|editor: &mut Editor, _| editor.set_selection(selection));
    Window { stage, recorder }
}

impl Window {
    fn press(&mut self, keys: &str) -> &mut Self {
        self.stage.press(keys);
        self
    }

    fn select(&mut self, ranges: &[(usize, usize)]) -> &mut Self {
        let ranges = ranges.iter().map(|(anchor, head)| Range::new(*anchor, *head)).collect();
        self.stage.act(|editor: &mut Editor, _| editor.set_selection(Selection::new(ranges, 0)));
        self
    }

    /// The text, with `|` at each cursor and `[` at the other end of what it selects.
    fn state(&mut self) -> String {
        self.stage.act(|editor: &mut Editor, _| {
            let mut text: Vec<char> = editor.document().buffer().read().rope().chars().collect();
            let mut marks: Vec<_> = editor
                .document()
                .selection()
                .iter()
                .flat_map(|range| {
                    let anchor = (!range.is_empty()).then_some((range.anchor, '['));
                    [Some((range.head, '|')), anchor]
                })
                .flatten()
                .collect();
            marks.sort();
            for (at, mark) in marks.into_iter().rev() {
                text.insert(at, mark);
            }
            text.into_iter().collect()
        })
    }

    /// Puts `text` on the clipboard as another program would.
    fn copied_elsewhere(&mut self, text: &str) {
        self.stage.act(|_: &mut Editor, ctx| {
            let mut globals = ctx.write_global_extensions().expect("the extensions");
            globals.get_or_default::<ClipboardCache>().set(ClipboardTarget::System, text.into());
        });
    }

    fn clipboard(&mut self) -> String {
        self.stage.act(|_: &mut Editor, ctx| {
            let globals = ctx.read_global_extensions().expect("the extensions");
            globals
                .get::<ClipboardCache>()
                .map(|cache| cache.get(ClipboardTarget::System).to_owned())
                .unwrap_or_default()
        })
    }
}

/// What pressing `keys` in `before` leaves.
#[track_caller]
fn check(before: &str, keys: &str, after: &str) {
    assert_eq!(window(before).press(keys).state(), after, "{keys} in {before:?}");
}

#[test]
fn typing_inserts_at_the_cursor_from_the_start() {
    check("|", "h i", "hi|");
    check("a|b", "X", "aX|b");
    check("|", "3 j", "3j|");
}

#[test]
fn every_motion_key_moves() {
    for (keys, after) in [
        ("Left", "one two\n  thre|e four\nfive"),
        ("Right", "one two\n  three |four\nfive"),
        ("Up", "one two|\n  three four\nfive"),
        ("Down", "one two\n  three four\nfive|"),
        ("Home", "one two\n  |three four\nfive"),
        ("End", "one two\n  three four|\nfive"),
        ("Ctrl+Home", "|one two\n  three four\nfive"),
        ("Ctrl+End", "one two\n  three four\nfive|"),
        ("Ctrl+Left", "one two\n  |three four\nfive"),
        ("Alt+Left", "one two\n  |three four\nfive"),
        ("Alt+b", "one two\n  |three four\nfive"),
        ("Ctrl+Right", "one two\n  three four|\nfive"),
        ("Alt+Right", "one two\n  three four|\nfive"),
        ("Alt+f", "one two\n  three four|\nfive"),
        ("PageUp", "one two|\n  three four\nfive"),
        ("PageDown", "one two\n  three four\nfive|"),
    ] {
        check("one two\n  three| four\nfive", keys, after);
    }
}

#[test]
fn shift_with_every_motion_key_selects_what_it_crosses() {
    for (keys, after) in [
        ("Shift+Left", "one two\n  thre|e[ four\nfive"),
        ("Shift+Right", "one two\n  three[ |four\nfive"),
        ("Shift+Up", "one two|\n  three[ four\nfive"),
        ("Shift+Down", "one two\n  three[ four\nfive|"),
        ("Shift+Home", "one two\n  |three[ four\nfive"),
        ("Shift+End", "one two\n  three[ four|\nfive"),
        ("Ctrl+Shift+Home", "|one two\n  three[ four\nfive"),
        ("Ctrl+Shift+End", "one two\n  three[ four\nfive|"),
        ("Ctrl+Shift+Left", "one two\n  |three[ four\nfive"),
        ("Alt+Shift+Left", "one two\n  |three[ four\nfive"),
        ("Ctrl+Shift+Right", "one two\n  three[ four|\nfive"),
        ("Alt+Shift+Right", "one two\n  three[ four|\nfive"),
        ("Shift+PageUp", "one two|\n  three[ four\nfive"),
        ("Shift+PageDown", "one two\n  three[ four\nfive|"),
    ] {
        check("one two\n  three| four\nfive", keys, after);
    }
}

#[test]
fn a_selection_grows_shrinks_and_collapses_to_an_edge() {
    check("|hello", "Shift+Right Shift+Right Shift+Right Shift+Left", "[he|llo");
    check("|hello", "Shift+Right Shift+Right Right", "he|llo");
    check("|hello", "Shift+Right Shift+Right Left", "|hello");
    check("a[bc|d", "Esc", "abc|d");
    check("a|b\nc", "Ctrl+a", "[ab\nc|");
}

#[test]
fn a_buffer_is_left_where_its_caret_is_drawn() {
    let mut window = window("|abcdef");
    window.press("Shift+Right Shift+Right Shift+Right");
    let left = window.stage.window().active_buffer_id().expect("a buffer");
    let buffers = window.stage.env().buffers().clone();
    let other = Buffer::builder().from_rope("other", Rope::from("x")).build().expect("a buffer");
    let other = engine::insert(&buffers, other);

    window.stage.handle(|ctx| ctx.set_active_buffer(other));

    let left = buffers.get(left).expect("open");
    assert_eq!(left.read().last_access().map(|access| access.position), Some(3));
}

#[test]
fn a_page_is_the_rows_in_view() {
    let text: String = (0..100).map(|line| format!("{line}\n")).collect();
    let mut window = window(&format!("|{text}"));
    let line = |window: &mut Window| window.state().split('|').next().unwrap().lines().count();
    window.press("PageDown");
    let page = line(&mut window);
    assert!((20..=24).contains(&page), "a 24-row window paged by {page}");
    assert_eq!(line(window.press("PageDown")), 2 * page);
    assert_eq!(line(window.press("PageUp PageUp")), 0);
}

#[test]
fn down_follows_the_rows_soft_wrap_draws() {
    let mut editor = EditorConfig::default();
    editor.soft_wrap.enable = true;
    let long = "word ".repeat(40);
    let mut window = window_with(&format!("|{long}\nlast"), editor);
    let state = window.press("Down").state();
    let at = state.find('|').unwrap();
    assert!(at > 0 && at < long.len(), "still on the first line, at {at}");
}

#[test]
fn typing_and_deleting_replace_the_selection() {
    for selected in ["a[bc|d", "a|bc[d"] {
        check(selected, "X", "aX|d");
        check(selected, "Backspace", "a|d");
        check(selected, "Delete", "a|d");
        check(selected, "Ctrl+Backspace", "a|d");
        check(selected, "Ctrl+Delete", "a|d");
        check(selected, "Enter", "a\n|d");
        check(selected, "Tab", "a    |d");
    }
    check("[all\nof it|", "x y", "xy|");
}

#[test]
fn with_nothing_selected_they_act_at_the_cursor() {
    check("ab|cd", "Backspace", "a|cd");
    check("ab|cd", "Delete", "ab|d");
    check("|ab", "Backspace", "|ab");
    check("ab|", "Delete", "ab|");
    check("  ab|", "Enter", "  ab\n  |");
    for keys in ["Ctrl+Backspace", "Alt+Backspace"] {
        check("one two| x", keys, "one | x");
    }
    for keys in ["Ctrl+Delete", "Alt+Delete", "Alt+d"] {
        check("one |two x", keys, "one | x");
    }
}

#[test]
fn a_terminal_paste_replaces_the_selection() {
    let mut window = window("a[bc|d");
    window.stage.paste("X\r\nY");
    assert_eq!(window.state(), "aX\nY|d", "in the buffer's line endings");
}

#[test]
fn tab_indents_the_lines_a_selection_spans() {
    check("[one\ntwo|\nx", "Tab", "    [one\n    two|\nx");
    check("[one\n|two", "Tab", "    [one\n|two");
    check("    [one\n    two|", "Shift+Tab", "[one\ntwo|");
    check("    one|", "Shift+Tab", "one|");
    check("|x", "Tab", "    |x");
}

#[test]
fn undo_and_redo_take_the_selection_with_them() {
    let mut window = window("a[bc|d");
    window.press("X");
    assert_eq!(window.press("Ctrl+z").state(), "a[bc|d");
    assert_eq!(window.press("Ctrl+y").state(), "aX|d");
    assert_eq!(window.press("Ctrl+z Ctrl+Z").state(), "aX|d");
}

#[test]
fn moving_between_edits_makes_them_separate_undo_steps() {
    check("|", "a b Left c Ctrl+z", "a|b");
}

#[test]
fn copy_leaves_the_text_and_cut_takes_it() {
    let mut window = window("a[bc|d");
    assert_eq!(window.press("Ctrl+c").state(), "a[bc|d");
    assert_eq!(window.clipboard(), "bc");
    assert_eq!(window.press("Ctrl+x").state(), "a|d");
    assert_eq!(window.press("End Ctrl+v Ctrl+v").state(), "adbcbc|");
}

#[test]
fn paste_replaces_the_selection() {
    check("[ab|cd", "Ctrl+c End Shift+Left Ctrl+v", "abcab|");
}

#[test]
fn with_nothing_selected_the_whole_line_is_copied_and_pasted_above() {
    check("one\nt|wo\nx", "Ctrl+c Ctrl+v", "one\ntwo\nt|wo\nx");
    check("one\n|two\nx", "Ctrl+c Ctrl+v", "one\ntwo\n|two\nx");
    check("one\nt|wo\nx", "Ctrl+x", "one\n|x");
    check("one\nt|wo\nx", "Ctrl+x Ctrl+Home Ctrl+v", "two\n|one\nx");
}

#[test]
fn a_last_line_with_no_line_ending_is_cut_whole() {
    let mut window = window("one\ntw|o");
    assert_eq!(window.press("Ctrl+x").state(), "one|");
    assert_eq!(window.clipboard(), "two\n");
    check("on|ly", "Ctrl+x", "|");
    check("on|ly", "Ctrl+x Ctrl+v", "only\n|");
    check("one\r\ntw|o", "Ctrl+x", "one|");
}

#[test]
fn a_copied_line_replaces_a_selection_where_it_is() {
    check("ab|\ncd", "Ctrl+c Down Shift+Left Ctrl+v", "ab\ncab\n|");
}

#[test]
fn lines_selected_or_copied_elsewhere_paste_at_the_cursor() {
    check("[ab\n|cd", "Ctrl+c End Ctrl+v", "ab\ncdab\n|");

    let mut window = window("a|b");
    window.press("Ctrl+c");
    window.copied_elsewhere("x\r\ny\n");
    assert_eq!(window.press("Ctrl+v").state(), "ax\ny\n|b");
}

#[test]
fn pasting_nothing_changes_nothing() {
    check("a[b|c", "Ctrl+v", "a[b|c");
}

#[test]
fn several_cursors_edit_together() {
    let mut window = window("|one two\nsix");
    window.select(&[(3, 3), (7, 7)]);
    assert_eq!(window.press("Ctrl+Backspace").state(), "| |\nsix");

    window.select(&[(0, 0), (1, 1)]);
    assert_eq!(window.press("Ctrl+x").state(), "|six", "the line they share, once");
    assert_eq!(window.clipboard(), " \n");
}

#[test]
fn cursors_in_one_word_delete_it_once() {
    let mut window = window("|hello");
    window.select(&[(2, 2), (4, 4)]);
    assert_eq!(window.press("Alt+Backspace").state(), "|o");
}

#[test]
fn save_asks_for_a_name_when_the_buffer_has_no_file() {
    let mut window = window("|a");
    window.recorder.take_actions();
    window.press("Ctrl+s");
    assert_eq!(window.recorder.take_actions_of::<SaveAs>().len(), 1);
}

#[test]
fn the_cursor_and_selection_are_drawn_between_characters() {
    let mut window = window("|hello");
    let selected = GlobalRuntime::built_in().expect("a runtime").theme().get(ui::SELECTION_PRIMARY);
    let (_, bare) = window.stage.draw_cells();
    let start = bare.expect("a cursor").position();
    let mut drawn = |keys: &str| {
        window.press(keys);
        let (cells, cursor) = window.stage.draw_cells();
        let highlighted = [0, 1, 2, 3, 4].map(|x| {
            let cell = cells[(start.x + x, start.y)].style();
            cell == cell.patch(selected)
        });
        (cursor.expect("a cursor").position().x - start.x, highlighted)
    };

    assert_eq!(drawn("Right"), (1, [false; 5]), "a bare cursor highlights nothing");
    assert_eq!(drawn("Shift+Right Shift+Right"), (3, [false, true, true, false, false]));
    assert_eq!(drawn("Shift+Left Shift+Left"), (1, [false; 5]), "nor an emptied selection");
    assert_eq!(drawn("Shift+Left"), (0, [true, false, false, false, false]));
}

#[test]
fn another_bare_cursor_is_marked_and_not_as_selected_text() {
    let theme = GlobalRuntime::built_in().expect("a runtime").theme().clone();
    let mut window = window("|hello");
    let start = window.stage.draw_cells().1.expect("a cursor").position();
    window.select(&[(0, 0), (2, 2), (3, 5)]);
    let (cells, _) = window.stage.draw_cells();
    let looks = |x: u16, key| {
        let cell = cells[(start.x + x, start.y)].style();
        cell == cell.patch(theme.get(key))
    };

    assert_eq!(
        [0, 1, 2, 3, 4].map(|x| looks(x, ui::CURSOR_SECONDARY)),
        [false, false, true, false, false]
    );
    assert_eq!([0, 1, 2, 3, 4].map(|x| looks(x, ui::SELECTION)), [false, false, false, true, true]);
}

#[test]
fn the_view_follows_the_cursor_not_the_character_before_it() {
    let text: String = (0..60).map(|line| format!("line {line}\n")).collect();
    let mut window = window(&format!("|{text}"));
    window.press("Ctrl+Shift+End");
    let (_, cursor) = window.stage.draw_cells();
    assert!(cursor.is_some(), "the empty last line is in view");
}

#[test]
fn default_keys_are_each_bound_once() {
    let mut keymaps = KeymapRegistry::new();
    install_default_keymap(engine::default_keys::<SimpleMovementPlugin>(&mut keymaps));
    let layer = &keymaps.layers()[0];
    let mut seen = HashSet::new();
    for binding in layer.bindings() {
        let keys = format!("{:?}", binding.sequence);
        assert!(seen.insert((binding.scope, keys.clone())), "{keys} is bound twice");
    }
}

#[test]
fn either_way_a_terminal_sends_ctrl_slash_toggles_comments() {
    for key in ["Ctrl+/", "Ctrl+7"] {
        let mut window = window("|text");
        window.press(key);
        let warning = Notification::warning("No comment tokens for this language");
        assert_eq!(window.recorder.take_events::<UserNotification>(), [warning], "{key}");
    }
}
