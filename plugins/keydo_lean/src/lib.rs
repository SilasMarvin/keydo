//! Lean beyond what any language server gives: the goals at the cursor, which lines the server
//! is still checking, and restarting a file whose imports changed.
//!
//! All of it comes from the server named [`LEAN`](keydo_lsp::config::LEAN), through `keydo_lsp`.

pub mod goal;
pub mod progress;
pub mod restart;

use std::collections::HashMap;
use std::collections::HashSet;

use keydo_core::buffer::events::BufferEdited;
use keydo_core::buffer::events::BufferRetargeted;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::CtxScope;
use keydo_core::context::Global;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::tui::widget::editor::events::SelectionChanged;
use keydo_core::window::WindowClosed;
use keydo_core::window::handle::Handle;
use keydo_lsp::LspPlugin;
use keydo_lsp::extension::ServerAnswered;
use keydo_lsp::extension::ServerNotified;
use keydo_lsp::extension::ServerStarted;
use keydo_lsp::extension::ServerStopped;
use keydo_lsp::extension::Stopped;
use keydo_types::BufferId;
use keydo_types::WindowId;

use crate::goal::At;
use crate::goal::GoalPanel;
use crate::progress::Processing;
use crate::progress::ProgressGutter;

pub struct LeanPlugin {
    /// The server's name in its definition.
    server: String,
    /// The language whose buffers this plugin serves.
    language: String,
    /// The columns the goal panel takes.
    goal_width: u16,
    /// Each window's goal panel, while it shows a Lean file.
    panels: HashMap<WindowId, Handle<GoalPanel>>,
    /// Whether the goal panel is put away in every window, until switched back on.
    hidden: bool,
    /// Windows a cursor has moved in, which showing the panel again reaches.
    windows: HashSet<WindowId>,
    /// Where each window last asked for goals.
    asked: HashMap<WindowId, At>,
}

impl LeanPlugin {
    pub fn new() -> Self {
        Self {
            server: "lean".into(),
            language: "lean".into(),
            goal_width: 50,
            panels: HashMap::new(),
            hidden: false,
            windows: HashSet::new(),
            asked: HashMap::new(),
        }
    }

    /// Asks the server defined as `name`.
    pub fn server(mut self, name: impl Into<String>) -> Self {
        self.server = name.into();
        self
    }

    /// Gives the goal panel `columns` columns.
    pub fn goal_width(mut self, columns: u16) -> Self {
        self.goal_width = columns;
        self
    }

    /// Whether the goal panel opens by itself in a window showing a Lean file; when `false`, it
    /// stays put away until [`ToggleLeanGoals`](crate::goal::ToggleLeanGoals) shows it.
    pub fn auto_open(mut self, open: bool) -> Self {
        self.hidden = !open;
        self
    }

    fn on_window_closed(&mut self, window_id: &WindowId) {
        self.panels.remove(window_id);
        self.windows.remove(window_id);
        self.asked.remove(window_id);
    }

    fn on_server_stopped(
        &mut self,
        stopped: &Stopped,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        if stopped.server == self.server {
            self.clear_progress(stopped, ctx);
            self.forget_goals(stopped, ctx);
        }
        Ok(())
    }

    /// Whether `buffer_id` is a Lean file.
    fn is_lean<S: CtxScope>(&self, buffer_id: BufferId, ctx: Ctx<'_, S>) -> bool {
        ctx.buffers().get(buffer_id).is_some_and(|buffer| {
            let buffer = buffer.read();
            buffer.language().is_some_and(|language| language.config.name() == self.language)
        })
    }
}

impl Default for LeanPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for LeanPlugin {
    type Requires = (LspPlugin,);

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.on::<SelectionChanged>().call(Self::on_selection_changed);
        registrar.on::<BufferEdited>().call(|lean, edit, ctx| {
            lean.ask_again(edit.buffer_id, Some(&edit.changes), ctx);
            Ok(())
        });
        registrar.on::<BufferRetargeted>().call(|lean, moved, ctx| {
            if let Some(buffer) = ctx.buffers().get(moved.buffer_id) {
                buffer.write().marks_mut().drop_namespace::<Processing>();
            }
            lean.refresh_goals(Some(moved.buffer_id), ctx)
        });
        registrar.on::<ServerStopped>().call(Self::on_server_stopped);
        registrar.on::<ServerStarted>().call(Self::on_server_started);
        registrar.on::<ServerAnswered>().call(Self::on_server_answered);
        registrar.on::<ServerNotified>().call(Self::on_server_notified);
        registrar.on::<WindowClosed>().call(|lean, window_id, _| {
            lean.on_window_closed(window_id);
            Ok(())
        });
        registrar.register_gutter("lean.progress", ProgressGutter);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;

    use keydo_core::action::Switch;
    use keydo_core::buffer::core::Buffer;
    use keydo_core::buffer::save::SaveTarget;
    use keydo_core::config::EditorConfig;
    use keydo_core::selection::Selection;
    use keydo_core::test::engine;
    use keydo_core::test::engine::Plugged;
    use keydo_core::test::engine::Recorder;
    use keydo_core::test::engine::Stage;
    use keydo_core::tui::widget::editor::Editor;
    use keydo_core::tui::widget::editor::events::SelectionChange;
    use keydo_lsp::extension::Answered;
    use keydo_lsp::extension::Ask;
    use keydo_lsp::extension::AskFailed;
    use keydo_lsp::extension::AskServer;
    use keydo_lsp::extension::Notified;
    use keydo_lsp::extension::Reopen;
    use keydo_lsp::extension::ReopenDocuments;
    use keydo_lsp::extension::Started;
    use serde_json::json;
    use tempfile::TempDir;

    use super::*;

    /// The plugin over one window showing a Lean file holding `text`.
    struct Fixture {
        plugged: Plugged<LeanPlugin>,
        stage: Stage,
        recorder: Arc<Recorder>,
        dir: TempDir,
    }

    fn fixture(text: &str) -> Fixture {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("A.lean");
        fs::write(&path, text).expect("write");
        let mut env = engine::env(EditorConfig::default());
        let plugged = Plugged::new(LeanPlugin::new().goal_width(30), &mut env);
        let configured = env.live_config().load();
        let buffer = Buffer::builder()
            .with_languages(configured.runtime.languages())
            .from_file(path)
            .build()
            .expect("a buffer");
        let recorder = Arc::new(Recorder::default());
        let stage = Stage::new(env, buffer, recorder.clone());
        Fixture { plugged, stage, recorder, dir }
    }

    impl Fixture {
        fn window_id(&self) -> WindowId {
            self.stage.window().id()
        }

        fn buffer_id(&self) -> BufferId {
            self.stage.buffer().id()
        }

        /// A window this fixture does not show.
        fn other_window_id(&self) -> WindowId {
            let shown = self.window_id();
            [1, 2].map(WindowId::new).into_iter().find(|&id| id != shown).expect("one differs")
        }

        /// A buffer this fixture does not hold.
        fn other_buffer_id(&self) -> BufferId {
            let held = self.buffer_id();
            [1, 2].map(BufferId::new).into_iter().find(|&id| id != held).expect("one differs")
        }

        fn move_to(&mut self, at: usize) {
            let change =
                SelectionChange::new(self.window_id(), self.buffer_id(), Selection::point(at), 0);
            self.stage.deliver::<SelectionChanged, _>(&mut self.plugged, change);
        }

        /// What the plugin asked `keydo_lsp` since last looked.
        fn asked(&self) -> Vec<Arc<Ask>> {
            self.recorder.take_actions_of::<AskServer>()
        }

        fn restart(&mut self) {
            let plugin = self.plugged.plugin();
            self.stage.handle(|ctx| plugin.restart_file(&(), ctx)).expect("restarted");
        }

        fn answer(&mut self, channel: &str, at: usize, result: serde_json::Value) {
            self.answer_about(channel, 0, at, Ok(result));
        }

        fn answer_about(
            &mut self,
            channel: &str,
            asked_at: u64,
            at: usize,
            result: Result<serde_json::Value, AskFailed>,
        ) {
            let (window_id, buffer_id) = (self.window_id(), self.buffer_id());
            let answered = Answered::new(window_id, channel, buffer_id, asked_at, Some(at), result);
            self.stage.deliver::<ServerAnswered, _>(&mut self.plugged, answered);
        }

        /// Reads the Lean file's buffer.
        fn read<R>(&self, read: impl FnOnce(&Buffer) -> R) -> R {
            let buffer_id = self.buffer_id();
            self.stage.read_only(|ctx| read(&ctx.buffers().get(buffer_id).expect("open").read()))
        }

        fn epoch(&self) -> u64 {
            self.read(|buffer| buffer.history().mutation_epoch())
        }

        /// Types `text` at the editor's cursor and tells the plugin of the edit.
        fn edit(&mut self, text: &str) {
            self.stage.type_text(text);
            for edit in self.recorder.take_events::<BufferEdited>() {
                self.stage.deliver::<BufferEdited, _>(&mut self.plugged, edit);
            }
        }

        fn save_as(&mut self, name: &str) {
            let id = self.buffer_id();
            let path = self.dir.path().join(name);
            self.stage.handle_windowless(|ctx| {
                SaveTarget::prepare(ctx.buffers(), id, path).unwrap().save(None, ctx).unwrap();
            });
            for moved in self.recorder.take_events::<BufferRetargeted>() {
                self.stage.deliver::<BufferRetargeted, _>(&mut self.plugged, moved);
            }
        }

        fn report_progress(&mut self) {
            let uri = self.read(|buffer| {
                let path = buffer.source().path().expect("a file");
                format!("file://{}", path.display())
            });
            let params = json!({
                "textDocument": { "uri": uri },
                "processing": [{ "range": { "start": { "line": 0, "character": 0 },
                                            "end": { "line": 1, "character": 0 } }, "kind": 1 }],
            });
            let notified = Notified::new("lean", "$/lean/fileProgress", params);
            self.stage.deliver::<ServerNotified, _>(&mut self.plugged, notified);
        }

        fn drawn(&mut self) -> String {
            self.stage.draw().join("\n")
        }
    }

    #[test]
    fn a_cursor_in_a_lean_file_asks_for_its_goals_and_docks_a_panel_showing_them() {
        let mut fixture = fixture("theorem t : True := by\n  trivial\n");

        fixture.move_to(25);

        let asked = fixture.asked();
        let methods: Vec<&str> = asked.iter().map(|ask| ask.method.as_str()).collect();
        assert_eq!(methods, ["$/lean/plainGoal", "$/lean/plainTermGoal"]);
        assert!(asked.iter().all(|ask| ask.server == "lean" && ask.at == Some(25)));
        assert!(fixture.drawn().contains("Nothing to prove here."));

        fixture.answer("keydo_lean.goals", 25, json!({ "rendered": "```lean\n⊢ True\n```" }));

        assert!(fixture.drawn().contains("⊢ True"));
    }

    #[test]
    fn an_answer_about_where_the_cursor_was_is_not_shown() {
        let mut fixture = fixture("theorem t : True := by\n  trivial\n");
        fixture.move_to(25);
        fixture.move_to(3);

        fixture.answer("keydo_lean.goals", 25, json!({ "rendered": "```lean\n⊢ True\n```" }));

        assert!(!fixture.drawn().contains("⊢ True"));
    }

    #[test]
    fn the_same_cursor_is_not_asked_about_twice() {
        let mut fixture = fixture("theorem t : True := by\n  trivial\n");
        fixture.move_to(25);
        let _first = fixture.asked();

        fixture.move_to(25);

        assert!(fixture.asked().is_empty());
    }

    #[test]
    fn an_edit_asks_again_and_only_the_answer_about_the_text_as_it_is_now_is_shown() {
        let mut fixture = fixture("theorem t : True := by\n  trivial\n");
        fixture.move_to(25);
        let before = fixture.epoch();
        let _first = fixture.asked();

        fixture.edit("-- ");

        let asked = fixture.asked();
        let latest: Vec<(&str, Option<usize>)> =
            asked.iter().rev().take(2).map(|ask| (ask.method.as_str(), ask.at)).collect();
        // The editor's cursor was at the start, so the three typed chars push 25 to 28.
        let expected = [("$/lean/plainTermGoal", Some(28)), ("$/lean/plainGoal", Some(28))];
        assert_eq!(latest, expected, "asked again where the cursor went");
        let goals = json!({ "rendered": "```lean\n⊢ True\n```" });
        fixture.answer_about("keydo_lean.goals", before, 28, Ok(goals.clone()));
        assert!(!fixture.drawn().contains("⊢ True"), "about the text before the edit");
        let now = fixture.epoch();
        fixture.answer_about("keydo_lean.goals", now, 28, Ok(goals));
        assert!(fixture.drawn().contains("⊢ True"));
    }

    #[test]
    fn a_failed_answer_says_why_in_place_of_the_goals_unless_an_answer_is_still_coming() {
        let mut fixture = fixture("theorem t : True := by\n  trivial\n");
        fixture.move_to(25);
        fixture.answer("keydo_lean.goals", 25, json!({ "rendered": "```lean\n⊢ True\n```" }));
        assert!(fixture.drawn().contains("⊢ True"));

        fixture.answer_about("keydo_lean.goals", 0, 25, Err(AskFailed::Behind));
        assert!(fixture.drawn().contains("⊢ True"), "asked again once the server catches up");

        let unattached = AskFailed::NotAttached { server: "lean".into() };
        fixture.answer_about("keydo_lean.goals", 0, 25, Err(unattached));
        let drawn = fixture.drawn();
        assert!(!drawn.contains("⊢ True"));
        assert!(drawn.contains("No goals: lean is not"), "{drawn}");
    }

    #[test]
    fn progress_bars_go_when_the_server_stops() {
        let mut fixture = fixture("theorem t : True := by\n  trivial\n");
        fixture.report_progress();
        let checking = |fixture: &Fixture| {
            fixture.read(|buffer| buffer.marks().get::<Processing>().map_or(0, |marks| marks.len()))
        };
        assert_eq!(checking(&fixture), 1);

        let elsewhere = Stopped::new("lean", vec![fixture.other_buffer_id()]);
        fixture.stage.deliver::<ServerStopped, _>(&mut fixture.plugged, elsewhere);
        assert_eq!(checking(&fixture), 1, "a session on other files stopped");

        let here = Stopped::new("lean", vec![fixture.buffer_id()]);
        fixture.stage.deliver::<ServerStopped, _>(&mut fixture.plugged, here);
        assert_eq!(checking(&fixture), 0);
    }

    #[test]
    fn save_as_updates_progress_and_goals_without_a_cursor_move() {
        let mut fixture = fixture("theorem t : True := by\n  trivial\n");
        fixture.move_to(0);
        let _first = fixture.asked();
        fixture.answer("keydo_lean.goals", 0, json!({ "rendered": "⊢ True" }));
        fixture.report_progress();
        assert!(fixture.drawn().contains("⊢ True"));
        assert!(fixture.read(|buffer| buffer.marks().get::<Processing>().is_some()));

        fixture.save_as("B.txt");
        assert!(fixture.read(|buffer| buffer.marks().get::<Processing>().is_none()));
        assert!(fixture.plugged.plugin().panels.is_empty());
        assert!(fixture.plugged.plugin().asked.is_empty());
        assert!(!fixture.drawn().contains("⊢ True"));
        assert!(fixture.asked().is_empty());

        fixture.save_as("C.lean");
        assert!(fixture.drawn().contains("Nothing to prove here."));
        assert_eq!(fixture.asked().len(), 2);

        fixture.answer("keydo_lean.goals", 0, json!({ "rendered": "⊢ True" }));
        fixture.save_as("D.lean");
        assert!(!fixture.drawn().contains("⊢ True"));
        assert_eq!(fixture.asked().len(), 2);
    }

    #[test]
    fn goals_lost_to_a_stopped_server_are_asked_again_once_it_serves_the_file_again() {
        let mut fixture = fixture("theorem t : True := by\n  trivial\n");
        fixture.stage.act::<Editor, _>(|editor, _| editor.set_selection(Selection::point(25)));
        fixture.move_to(25);
        let _first = fixture.asked();
        fixture.answer("keydo_lean.goals", 25, json!({ "rendered": "```lean\n⊢ True\n```" }));

        let stopped = Stopped::new("lean", vec![fixture.buffer_id()]);
        fixture.stage.deliver::<ServerStopped, _>(&mut fixture.plugged, stopped);
        let gone = AskFailed::Disconnected { server: "lean".into() };
        fixture.answer_about("keydo_lean.expected", 0, 25, Err(gone));
        let drawn = fixture.drawn();
        assert!(drawn.contains("lean stopped") && !drawn.contains("⊢ True"), "{drawn}");
        assert!(!drawn.contains("went away"), "a question the stop withdrew");

        let elsewhere = Started::new("lean", vec![fixture.other_buffer_id()]);
        fixture.stage.deliver::<ServerStarted, _>(&mut fixture.plugged, elsewhere);
        assert!(fixture.asked().is_empty(), "started for other files");

        let here = Started::new("lean", vec![fixture.buffer_id()]);
        fixture.stage.deliver::<ServerStarted, _>(&mut fixture.plugged, here);
        let asked = fixture.asked();
        assert_eq!(asked.len(), 2, "goals and expected type");
        assert!(asked.iter().all(|ask| ask.at == Some(25)));
        fixture.answer("keydo_lean.goals", 25, json!({ "rendered": "```lean\n⊢ True\n```" }));
        assert!(fixture.drawn().contains("⊢ True"));
    }

    #[test]
    fn a_restart_asks_again_only_in_windows_showing_the_restarted_file() {
        let mut fixture = fixture("theorem t : True := by\n  trivial\n");
        fixture.move_to(25);
        let _first = fixture.asked();
        let (elsewhere, other) = (fixture.other_window_id(), (fixture.other_buffer_id(), 0, 4));
        fixture.plugged.plugin().asked.insert(elsewhere, other);

        fixture.restart();

        let asked = fixture.asked();
        assert_eq!(asked.len(), 2);
        assert!(asked.iter().all(|ask| ask.buffer_id == fixture.buffer_id()));
        assert_eq!(fixture.plugged.plugin().asked.get(&elsewhere), Some(&other));
    }

    #[test]
    fn a_restart_reopens_the_file_and_asks_for_its_goals_again() {
        let mut fixture = fixture("theorem t : True := by\n  trivial\n");
        fixture.move_to(25);
        let _first = fixture.asked();

        fixture.restart();

        let reopened = fixture.recorder.take_actions_of::<ReopenDocuments>();
        let asked = fixture.asked().len();
        assert_eq!(
            reopened,
            [Arc::new(Reopen { server: "lean".into(), buffer_ids: vec![fixture.buffer_id()] })]
        );
        assert_eq!(asked, 2, "goals and expected type, asked after the reopen");
    }

    #[test]
    fn restarting_all_files_reopens_each_lean_file() {
        let mut fixture = fixture("theorem t : True := trivial\n");
        let path = fixture.dir.path().join("B.lean");
        fs::write(&path, "theorem u : True := trivial\n").expect("write");
        let plugin = fixture.plugged.plugin();
        let other = fixture.stage.handle(|ctx| {
            let languages = ctx.runtime().languages();
            let lean = Buffer::builder().with_languages(languages).from_file(path).build();
            let lean = ctx.insert_buffer(lean.expect("a buffer"));
            let notes = Buffer::builder().scratch("notes").build().expect("a buffer");
            let _notes = ctx.insert_buffer(notes);
            plugin.restart_all_files(&(), ctx).expect("restarted");
            lean.id()
        });

        let reopened = fixture.recorder.take_actions_of::<ReopenDocuments>();
        let mut reopened = reopened[0].buffer_ids.clone();
        reopened.sort();
        let mut lean = [fixture.buffer_id(), other];
        lean.sort();
        assert_eq!(reopened, lean);
    }

    /// The goal panel's rows, from its rule to the window's right edge, less trailing spaces.
    fn panel_rows(fixture: &mut Fixture, width: u16) -> Vec<String> {
        let from = usize::from(width - 30);
        fixture
            .stage
            .draw()
            .iter()
            .map(|row| row.chars().skip(from).collect::<String>().trim_end().to_string())
            .collect()
    }

    #[test]
    fn the_panel_is_a_ruled_off_sidebar_whose_long_goals_wrap_at_spaces() {
        let mut fixture = fixture("theorem t : True := by\n  trivial\n");
        fixture.stage.resize(70, 7);
        fixture.move_to(25);

        let nothing = panel_rows(&mut fixture, 70);
        assert_eq!(nothing[0], "│ Nothing to prove here.");
        assert!(nothing[1..].iter().all(|row| row == "│"), "{nothing:#?}");

        let goals = "```lean\nn b : Nat\n⊢ n + 1 + b + 2 * n = b + (n + 1) + 2 * n\n```";
        fixture.answer("keydo_lean.goals", 25, json!({ "rendered": goals }));
        assert_eq!(
            panel_rows(&mut fixture, 70),
            [
                "│ Goals",
                "│",
                "│ n b : Nat",
                "│ ⊢ n + 1 + b + 2 * n = b +",
                "│   (n + 1) + 2 * n",
                "│",
                "│",
            ]
        );
    }

    #[test]
    fn the_panel_put_away_stays_away_until_switched_back_on() {
        let mut fixture = fixture("theorem t : True := by\n  trivial\n");
        fixture.move_to(25);
        let _first = fixture.asked();
        let plugin = fixture.plugged.plugin();

        fixture.stage.handle(|ctx| plugin.toggle_goals(&Switch::Toggle, ctx)).expect("switched");
        assert!(!fixture.drawn().contains("Nothing to prove"), "put away");
        fixture.move_to(3);
        assert!(fixture.asked().is_empty() && !fixture.drawn().contains("Nothing to prove"));

        let plugin = fixture.plugged.plugin();
        fixture.stage.handle(|ctx| plugin.toggle_goals(&Switch::Toggle, ctx)).expect("switched");
        assert_eq!(fixture.asked().len(), 2, "asked about the editor's cursor");
        assert!(fixture.drawn().contains("Nothing to prove"));
    }

    #[test]
    fn a_panel_not_opened_by_itself_waits_to_be_switched_on() {
        let mut fixture = fixture("theorem t : True := by\n  trivial\n");
        let plugin = fixture.plugged.plugin();
        *plugin = std::mem::take(plugin).auto_open(false);

        fixture.move_to(25);
        fixture.save_as("B.lean");
        assert!(fixture.asked().is_empty() && !fixture.drawn().contains("Nothing to prove"));

        let plugin = fixture.plugged.plugin();
        fixture.stage.handle(|ctx| plugin.toggle_goals(&Switch::Toggle, ctx)).expect("switched");
        assert!(fixture.drawn().contains("Nothing to prove"));
    }
}
