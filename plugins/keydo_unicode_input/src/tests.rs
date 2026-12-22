use std::sync::Arc;

use keydo_core::buffer::core::Buffer;
use keydo_core::config::EditorConfig;
use keydo_core::input::TextIntent;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::plugin::deps::ratatui::style::Modifier;
use keydo_core::register_mode;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::test::runtime;
use keydo_core::test::runtime::Plugged;
use keydo_core::test::runtime::Recorder;
use keydo_core::test::runtime::Stage;
use keydo_core::transaction::Transaction;

use super::*;

struct TestInsert;

impl Mode for TestInsert {
    const ID: &'static str = "keydo_unicode_input.test.insert";
    const TITLE: &'static str = "Insert";
    const DESCRIPTION: &'static str = "Typing text, in a test.";
    type Widget = Editor;
}

register_mode!(TestInsert);

struct TestNormal;

impl Mode for TestNormal {
    const ID: &'static str = "keydo_unicode_input.test.normal";
    const TITLE: &'static str = "Normal";
    const DESCRIPTION: &'static str = "Not typing text, in a test.";
    type Widget = Editor;
}

register_mode!(TestNormal);

/// The plugin over one window showing `text` in `language`, its editor in insert mode.
struct Fixture {
    plugged: Plugged<UnicodeInputPlugin>,
    stage: Stage,
    recorder: Arc<Recorder>,
}

fn fixture_with(plugin: UnicodeInputPlugin, text: &str, language: Option<&str>) -> Fixture {
    let env = runtime::env(EditorConfig::default());
    let plugged = Plugged::new(plugin, &env);
    let configured = env.live_config().load();
    let languages = configured.runtime.languages();
    let mut builder = Buffer::builder().with_languages(languages).from_rope("shown", text.into());
    if let Some(name) = language {
        builder = builder.with_language(languages.language_for_name(name).expect("a language"));
    }
    let buffer = builder.build().expect("a buffer");
    let recorder = Arc::new(Recorder::default());
    let stage = Stage::new(env, buffer, recorder.clone());
    let mut fixture = Fixture { plugged, stage, recorder };
    fixture.enter::<TestInsert>();
    fixture
}

fn fixture(text: &str) -> Fixture {
    fixture_with(UnicodeInputPlugin::new(), text, Some("lean"))
}

impl Fixture {
    /// Types `keys` one at a time, the plugin handling what each leads to before the next.
    fn type_keys(&mut self, keys: &str) {
        for key in keys.chars() {
            self.stage.type_text(&key.to_string());
            self.pump();
        }
    }

    fn enter<M: Mode<Widget = Editor>>(&mut self) {
        let editor = self.stage.main::<Editor>();
        self.stage.handle(|ctx| ctx.set_mode::<M>(editor));
        self.pump();
    }

    fn select(&mut self, selection: Selection) {
        self.stage.act(|editor: &mut Editor, _| editor.set_selection(selection));
        self.pump();
    }

    fn undo(&mut self) {
        self.stage.act(|editor: &mut Editor, ctx| editor.undo(ctx.runtime()));
        self.pump();
    }

    /// Hands the plugin every event dispatched so far, and what those dispatch, in order.
    fn pump(&mut self) {
        for _ in 0..100 {
            let events = self.recorder.take();
            if events.is_empty() {
                return;
            }
            for event in events {
                self.stage.deliver_event(&mut self.plugged, event);
            }
        }
        panic!("events still dispatch more after 100 rounds");
    }

    fn text(&self) -> String {
        self.stage.env().buffers().get_from_handle(self.stage.buffer()).read().rope().to_string()
    }

    fn heads(&mut self) -> Vec<usize> {
        self.stage.act(|editor: &mut Editor, _| {
            editor.document().selection().iter().map(|range| range.head).collect()
        })
    }

    /// Which of the first row's first `width` cells are underlined.
    fn underlined(&mut self, width: u16) -> Vec<bool> {
        let (cells, _) = self.stage.draw_cells();
        (0..width).map(|x| cells[(x, 0)].modifier.contains(Modifier::UNDERLINED)).collect()
    }
}

#[test]
fn a_char_that_begins_no_key_puts_the_symbol_in_and_stays_after_it() {
    let mut fixture = fixture("");

    fixture.type_keys("\\sigma ");

    assert_eq!(fixture.text(), "σ ");
    assert_eq!(fixture.heads(), [2]);
}

#[test]
fn an_abbreviation_naming_one_key_and_beginning_no_other_goes_in_at_once() {
    let mut fixture = fixture("");

    fixture.type_keys("\\alpha");

    assert_eq!(fixture.text(), "α");
    assert_eq!(fixture.heads(), [1]);
}

#[test]
fn an_abbreviation_that_begins_a_longer_key_waits_then_goes_in_as_the_shortest() {
    let mut fixture = fixture("");

    fixture.type_keys("\\to");
    assert_eq!(fixture.text(), "\\to");

    fixture.type_keys(" ");
    assert_eq!(fixture.text(), "→ ");
}

#[test]
fn the_longer_key_goes_in_once_typed() {
    let mut fixture = fixture("");

    fixture.type_keys("\\top");

    assert_eq!(fixture.text(), "⊤");
}

#[test]
fn what_follows_the_longest_prefix_that_begins_a_key_is_kept() {
    let mut fixture = fixture("");

    fixture.type_keys("\\alp7");

    assert_eq!(fixture.text(), "α7");
}

#[test]
fn two_leaders_are_one_leader_that_starts_nothing() {
    let mut fixture = fixture("");

    fixture.type_keys("\\\\");
    assert_eq!(fixture.text(), "\\");

    fixture.type_keys("alpha");
    assert_eq!(fixture.text(), "\\alpha");
}

#[test]
fn a_symbol_with_a_cursor_puts_the_cursor_there() {
    let mut fixture = fixture("");

    fixture.type_keys("\\<>");

    assert_eq!(fixture.text(), "⟨⟩");
    assert_eq!(fixture.heads(), [1]);
}

#[test]
fn moving_the_cursor_out_of_an_abbreviation_puts_it_in() {
    let mut fixture = fixture("x ");
    fixture.select(Selection::point(2));
    fixture.type_keys("\\alp");

    fixture.select(Selection::point(0));

    assert_eq!(fixture.text(), "x α");
    assert_eq!(fixture.heads(), [0]);
}

#[test]
fn moving_the_cursor_within_an_abbreviation_leaves_it_pending() {
    let mut fixture = fixture("");
    fixture.type_keys("\\alp");

    fixture.select(Selection::point(2));

    assert_eq!(fixture.text(), "\\alp");
}

#[test]
fn leaving_the_mode_it_was_typed_in_puts_it_in() {
    let mut fixture = fixture("");
    fixture.type_keys("\\alp");

    fixture.enter::<TestNormal>();

    assert_eq!(fixture.text(), "α");
}

#[test]
fn a_language_not_configured_is_left_alone() {
    let mut fixture = fixture_with(UnicodeInputPlugin::new(), "", None);

    fixture.type_keys("\\alpha ");

    assert_eq!(fixture.text(), "\\alpha ");
}

#[test]
fn undoing_a_replacement_gives_back_what_was_typed_and_leaves_it() {
    let mut fixture = fixture("");
    fixture.type_keys("\\sigma ");

    fixture.undo();

    assert_eq!(fixture.text(), "\\sigma ");
    fixture.type_keys("x");
    assert_eq!(fixture.text(), "\\sigma x");
}

#[test]
fn each_cursor_types_its_own_abbreviation_and_they_go_in_together() {
    let mut fixture = fixture("a\nb\n");
    let ends = [Range::point(1), Range::point(3)];
    fixture.select(Selection::new(ends.into_iter().collect(), 0));

    fixture.type_keys("\\bet");
    assert_eq!(fixture.text(), "a\\bet\nb\\bet\n");
    fixture.type_keys("a");

    assert_eq!(fixture.text(), "aβ\nbβ\n");
    assert_eq!(fixture.heads(), [2, 5]);
    fixture.undo();
    assert_eq!(fixture.text(), "a\\beta\nb\\beta\n", "both went in as one step");
}

#[test]
fn a_pending_abbreviation_is_underlined_in_the_mode_it_was_typed_in() {
    let mut fixture = fixture("x ");
    fixture.select(Selection::point(2));

    fixture.type_keys("\\al");

    assert_eq!(fixture.underlined(6), [false, false, true, true, true, false]);
}

#[test]
fn a_configured_leader_language_and_abbreviation_are_used() {
    let plugin = UnicodeInputPlugin::empty()
        .languages(["markdown"])
        .leader(';')
        .abbreviation("ok", "✓")
        .eager(false);
    let mut fixture = fixture_with(plugin, "", Some("markdown"));

    fixture.type_keys(";ok");
    assert_eq!(fixture.text(), ";ok");

    fixture.type_keys(" ");
    assert_eq!(fixture.text(), "✓ ");
}

impl Fixture {
    fn pending_count(&self) -> usize {
        let buffer = self.stage.env().buffers().get_from_handle(self.stage.buffer());
        let buffer = buffer.read();
        buffer.extensions().get::<Pending>().map_or(0, |pending| pending.iter().count())
    }
}

#[test]
fn closing_the_window_an_abbreviation_was_typed_in_drops_it() {
    let mut fixture = fixture("");
    fixture.type_keys("\\alp");
    assert_eq!(fixture.pending_count(), 1);

    let window = fixture.stage.window().id();
    fixture.stage.deliver::<WindowClosed, _>(&mut fixture.plugged, window);

    assert_eq!(fixture.pending_count(), 0);
    assert_eq!(fixture.text(), "\\alp");
}

#[test]
fn a_replacement_measured_before_the_buffer_moved_on_is_refused() {
    let mut fixture = fixture("");
    fixture.type_keys("\\alp");
    let (version, tracked) = {
        let buffer = fixture.stage.env().buffers().get_from_handle(fixture.stage.buffer());
        let mut buffer = buffer.write();
        let pending = buffer.extensions_mut().get_mut::<Pending>().expect("pending");
        (pending.version, pending.take(|_| true))
    };
    fixture.stage.act(|editor: &mut Editor, ctx| {
        let edit = {
            let buffer = editor.document().buffer().read();
            // After the abbreviation, so its range still holds what was typed.
            Transaction::change(buffer.rope(), [(4, 4, Some("x".into()))].into_iter())
        };
        editor.apply_change(edit, ctx.runtime())
    });

    let buffer_id = fixture.stage.buffer().id();
    let editor = fixture.stage.main::<Editor>();
    let plugin = fixture.plugged.plugin();
    fixture.stage.handle(|ctx| plugin.put_in(Some(editor), buffer_id, version, &tracked, ctx));

    assert_eq!(fixture.text(), "\\alpx");
}

#[test]
fn showing_another_buffer_drops_only_what_that_window_typed_in_the_one_it_left() {
    let mut fixture = fixture("");
    fixture.type_keys("\\al");
    let other_window: WindowId = fixture.stage.window().id().wrapping_add(1);
    // A leader typed at the start in another window showing the same buffer.
    let buffer = fixture.stage.env().buffers().get_from_handle(fixture.stage.buffer());
    {
        let mut buffer = buffer.write();
        let change = Transaction::change(buffer.rope(), [(0, 0, Some("\\".into()))].into_iter());
        let epoch = buffer.history().mutation_epoch();
        let configured = fixture.stage.env().live_config().load();
        buffer.apply(change.changes(), epoch, configured.runtime.languages()).expect("applies");
    }
    for edit in fixture.stage.edits() {
        let typed = BufferEdit::new(
            edit.buffer_id,
            edit.changes,
            edit.version,
            Some(other_window),
            Some(ModeId::of::<TestInsert>()),
        );
        fixture.stage.deliver::<BufferEdited, _>(&mut fixture.plugged, typed);
    }
    fixture.pump();
    assert_eq!(fixture.pending_count(), 2);

    let elsewhere = fixture
        .stage
        .env()
        .buffers()
        .insert(Buffer::builder().from_rope("elsewhere", "".into()).build().expect("a buffer"));
    fixture.stage.handle(|ctx| ctx.set_active_buffer(elsewhere));
    fixture.pump();

    let windows: Vec<WindowId> = {
        let buffer = buffer.read();
        let pending = buffer.extensions().get::<Pending>().expect("pending");
        pending.iter().map(|tracked| tracked.origin.window).collect()
    };
    assert_eq!(windows, [other_window]);
    assert_eq!(buffer.read().rope().to_string(), "\\\\al");
}

#[test]
fn an_abbreviation_put_in_after_enter_leaves_the_new_line_clearable() {
    let mut fixture = fixture("  ");
    fixture.select(Selection::point(2));
    fixture.type_keys("\\alp");
    fixture.stage.input(TextIntent::Enter);
    fixture.pump();
    assert_eq!(fixture.text(), "  α\n  ");

    let cleared =
        fixture.stage.act(|editor: &mut Editor, ctx| editor.clear_untouched_indent(ctx.runtime()));

    assert!(cleared);
    assert_eq!(fixture.text(), "  α\n");
}
