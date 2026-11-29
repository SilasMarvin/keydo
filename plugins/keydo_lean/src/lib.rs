//! Lean beyond what any language server gives: the goals at the cursor, which lines the server
//! is still checking, and restarting a file whose imports changed.
//!
//! Both come from the server named `lean` in `languages.toml`, through `keydo_lsp`.

pub mod goal;
pub mod progress;
pub mod restart;

use std::collections::HashMap;
use std::collections::HashSet;

use keydo_core::buffer::BufferId;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::tui::widget::editor::events::SelectionChanged;
use keydo_core::window::RenderHandle;
use keydo_core::window::WindowClosed;
use keydo_core::window::WindowId;
use keydo_lsp::extension::ServerAnswered;
use keydo_lsp::extension::ServerNotified;

use crate::goal::GoalPanel;
use crate::progress::ProgressGutter;

pub struct LeanPlugin {
    /// The server's name in `languages.toml`.
    server: String,
    /// The language whose buffers this plugin serves.
    language: String,
    /// The columns the goal panel takes.
    goal_width: u16,
    /// Each window's goal panel, while it shows a Lean file.
    panels: HashMap<WindowId, RenderHandle<GoalPanel>>,
    /// Windows whose goal panel the user put away.
    hidden: HashSet<WindowId>,
    /// Where each window last asked for goals: the buffer, its version and the cursor.
    asked: HashMap<WindowId, (BufferId, u64, usize)>,
}

impl LeanPlugin {
    pub fn new() -> Self {
        Self {
            server: "lean".into(),
            language: "lean".into(),
            goal_width: 50,
            panels: HashMap::new(),
            hidden: HashSet::new(),
            asked: HashMap::new(),
        }
    }

    /// Asks the server named `name` in `languages.toml`.
    pub fn server(mut self, name: impl Into<String>) -> Self {
        self.server = name.into();
        self
    }

    /// Gives the goal panel `columns` columns.
    pub fn goal_width(mut self, columns: u16) -> Self {
        self.goal_width = columns;
        self
    }

    fn on_window_closed(&mut self, window_id: &WindowId) -> PluginResult {
        self.panels.remove(window_id);
        self.hidden.remove(window_id);
        self.asked.remove(window_id);
        Ok(())
    }

    /// Whether `buffer_id` is a Lean file.
    fn is_lean(&self, buffer_id: BufferId, ctx: &dyn ExecutionContext) -> bool {
        ctx.buffers().get(buffer_id).is_some_and(|buffer| {
            let buffer = buffer.read();
            buffer.language.as_ref().is_some_and(|language| language.config.name == self.language)
        })
    }
}

impl Default for LeanPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for LeanPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        registrar.on::<SelectionChanged>().call(Self::on_selection_changed);
        registrar.on::<ServerAnswered>().call(Self::on_server_answered);
        registrar.on::<ServerNotified>().call(Self::on_server_notified);
        registrar.on::<WindowClosed>().call(Self::on_window_closed);
        registrar.register_gutter(ProgressGutter);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;

    use keydo_core::buffer::core::Buffer;
    use keydo_core::config::EditorConfig;
    use keydo_core::keymap::ParamsSource;
    use keydo_core::selection::Selection;
    use keydo_core::test::runtime;
    use keydo_core::test::runtime::Plugged;
    use keydo_core::test::runtime::Recorder;
    use keydo_core::test::runtime::Stage;
    use keydo_core::tui::widget::editor::events::SelectionChange;
    use keydo_lsp::extension::Answered;
    use keydo_lsp::extension::Ask;
    use keydo_lsp::extension::Reopen;
    use serde_json::json;
    use tempfile::TempDir;

    use super::*;
    use crate::restart::Restart;

    /// The plugin over one window showing a Lean file holding `text`.
    struct Fixture {
        plugged: Plugged<LeanPlugin>,
        stage: Stage,
        recorder: Arc<Recorder>,
        _dir: TempDir,
    }

    fn fixture(text: &str) -> Fixture {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("A.lean");
        fs::write(&path, text).expect("write");
        let env = runtime::env(EditorConfig::default());
        let plugged = Plugged::new(LeanPlugin::new().goal_width(30), &env);
        let configured = env.live_config.load();
        let buffer = Buffer::builder()
            .with_loader(configured.runtime.syntax_loader())
            .from_file(path)
            .build()
            .expect("a buffer");
        let recorder = Arc::new(Recorder::default());
        let stage = Stage::new(env, buffer, recorder.clone());
        Fixture { plugged, stage, recorder, _dir: dir }
    }

    impl Fixture {
        fn window_id(&self) -> WindowId {
            self.stage.window().id
        }

        fn buffer_id(&self) -> BufferId {
            self.stage.buffer().id()
        }

        fn move_to(&mut self, at: usize) {
            let change = SelectionChange {
                window: self.window_id(),
                buffer_id: self.buffer_id(),
                selection: Selection::point(at),
                version: 0,
            };
            self.stage.deliver::<SelectionChanged, _>(&mut self.plugged, change);
        }

        /// What the plugin asked `keydo_lsp` since last looked.
        fn asked(&self) -> Vec<Ask> {
            self.recorder
                .take_actions()
                .into_iter()
                .filter_map(|invocation| match invocation.params {
                    ParamsSource::Static(params) => params.downcast_ref::<Ask>().cloned(),
                    _ => None,
                })
                .collect()
        }

        fn restart(&mut self, restart: Restart) {
            let plugin = self.plugged.plugin();
            self.stage.handle(|ctx| plugin.restart_file(&restart, ctx)).expect("restarted");
        }

        fn answer(&mut self, channel: &str, at: usize, result: serde_json::Value) {
            let answered = Answered {
                window_id: self.window_id(),
                channel: channel.into(),
                buffer_id: self.buffer_id(),
                asked_at: 0,
                at: Some(at),
                result: Ok(result),
            };
            self.stage.deliver::<ServerAnswered, _>(&mut self.plugged, answered);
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
    fn a_restart_reopens_the_file_and_asks_for_its_goals_again() {
        let mut fixture = fixture("theorem t : True := by\n  trivial\n");
        fixture.move_to(25);
        let _first = fixture.asked();

        fixture.restart(Restart::Current);

        let actions = fixture.recorder.take_actions();
        let reopened: Vec<&Reopen> = actions
            .iter()
            .filter_map(|invocation| match &invocation.params {
                ParamsSource::Static(params) => params.downcast_ref::<Reopen>(),
                _ => None,
            })
            .collect();
        let asked = actions
            .iter()
            .filter(|invocation| matches!(&invocation.params, ParamsSource::Static(params) if params.downcast_ref::<Ask>().is_some()))
            .count();
        assert_eq!(
            reopened,
            [&Reopen { server: "lean".into(), buffer_ids: vec![fixture.buffer_id()] }]
        );
        assert_eq!(asked, 2, "goals and expected type, asked after the reopen");
    }
}
