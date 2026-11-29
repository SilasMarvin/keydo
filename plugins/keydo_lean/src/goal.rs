//! The goals at the cursor, in a panel docked to the right of each window showing a Lean file:
//! what is left to prove there, and the type the term there is expected to have.

use std::any::Any;

use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::buffer::BufferId;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::register_action;
use keydo_core::tui::markdown::FenceHighlighter;
use keydo_core::tui::markdown::Header;
use keydo_core::tui::popup::MarkdownPanel;
use keydo_core::tui::widget::CurrentWidgetContext;
use keydo_core::tui::widget::DockPosition;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::ViewContext;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::events::SelectionChange;
use keydo_core::window::WindowId;
use keydo_lsp::extension;
use keydo_lsp::extension::Answered;
use keydo_lsp::extension::Ask;
use serde_json::Map;
use serde_json::Value;

use crate::LeanPlugin;

/// The channel goals are asked on, so the next ask withdraws the last.
const GOALS: &str = "keydo_lean.goals";
/// The same for the expected type.
const EXPECTED: &str = "keydo_lean.expected";
/// Where the panel sits among a window's docked widgets.
const DOCK_PRIORITY: u8 = 50;

/// What the server said about the cursor, drawn as markdown.
#[derive(Debug, Default)]
pub struct GoalPanel {
    /// `$/lean/plainGoal`'s markdown; `None` outside a tactic block.
    goals: Option<String>,
    /// `$/lean/plainTermGoal`'s type; `None` where no term is expected.
    expected: Option<String>,
    markdown: String,
}

impl GoalPanel {
    fn show(&mut self, shown: Shown) {
        match shown {
            Shown::Goals(goals) => self.goals = goals,
            Shown::Expected(expected) => self.expected = expected,
        }
        self.markdown = markdown(self.goals.as_deref(), self.expected.as_deref());
    }
}

/// One answer's worth of the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Shown {
    Goals(Option<String>),
    Expected(Option<String>),
}

impl Shown {
    /// What the answer on `channel` shows, or `None` when the channel is not this plugin's.
    fn of(channel: &str, result: &Value) -> Option<Self> {
        let text = |field: &str| result[field].as_str().map(str::to_string);
        match channel {
            GOALS => Some(Self::Goals(text("rendered"))),
            EXPECTED => Some(Self::Expected(text("goal"))),
            _ => None,
        }
    }
}

fn markdown(goals: Option<&str>, expected: Option<&str>) -> String {
    let mut parts = Vec::new();
    if let Some(goals) = goals {
        parts.push(format!("**Goals**\n\n{goals}"));
    }
    if let Some(expected) = expected {
        parts.push(format!("**Expected type**\n\n```lean\n{expected}\n```"));
    }
    if parts.is_empty() {
        return "*Nothing to prove here.*".into();
    }
    parts.join("\n\n")
}

impl Renderable for GoalPanel {
    fn render(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        ctx: &ViewContext,
        _current: CurrentWidgetContext,
    ) {
        let theme = ctx.runtime().theme();
        let highlight = FenceHighlighter::new(ctx.runtime().syntax_loader(), theme);
        MarkdownPanel::new(Header::Absent, &self.markdown)
            .render(area, buf, theme, &highlight, None);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub struct ToggleGoals;

impl KeydoAction for ToggleGoals {
    const ID: &'static str = "keydo_lean.toggle_goals";
    const TITLE: &'static str = "Toggle Goals";
    const DESCRIPTION: &'static str = "Show or put away the goals at the cursor in a Lean file.";
    const CATEGORY: &'static str = "Lean";
    type Params = ();
    type Target = PluginTarget<LeanPlugin>;
}

register_action!(ToggleGoals, crate::LeanPlugin::toggle_goals);

impl LeanPlugin {
    pub(crate) fn on_selection_changed(
        &mut self,
        change: &SelectionChange,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let window_id = change.window;
        if !self.is_lean(change.buffer_id, ctx) {
            self.put_away(window_id, ctx);
            return Ok(());
        }
        if self.hidden.contains(&window_id) {
            return Ok(());
        }
        let Some(buffer) = ctx.buffers().get(change.buffer_id) else { return Ok(()) };
        let cursor = change.selection.primary().cursor(buffer.read().rope.slice(..));
        self.ask_goals(window_id, (change.buffer_id, change.version, cursor), ctx);
        Ok(())
    }

    pub(crate) fn toggle_goals(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(window_id) = ctx.current_window_id() else {
            return Ok(PluginActionOutcome::Done);
        };
        if !self.hidden.remove(&window_id) {
            self.hidden.insert(window_id);
            self.put_away(window_id, ctx);
            return Ok(PluginActionOutcome::Done);
        }
        if let Some(at) = cursor_of(window_id, ctx)
            && self.is_lean(at.0, ctx)
        {
            self.ask_goals(window_id, at, ctx);
        }
        Ok(PluginActionOutcome::Done)
    }

    /// Docks the window's panel if it has none, and asks about `at`: a buffer, its version and
    /// the cursor.
    pub(crate) fn ask_goals(
        &mut self,
        window_id: WindowId,
        at: (BufferId, u64, usize),
        ctx: &mut dyn ExecutionContext,
    ) {
        if !self.panels.contains_key(&window_id) {
            let Some(mut window) = ctx.window(window_id) else { return };
            let panel = GoalPanel { markdown: markdown(None, None), ..GoalPanel::default() };
            let handle = window.add_docked_render_only(
                panel,
                DockPosition::Right,
                self.goal_width,
                DOCK_PRIORITY,
            );
            self.panels.insert(window_id, handle);
        }
        if self.asked.insert(window_id, at) == Some(at) {
            return;
        }
        let (buffer_id, _, cursor) = at;
        for (method, channel) in [("$/lean/plainGoal", GOALS), ("$/lean/plainTermGoal", EXPECTED)] {
            let ask = Ask {
                server: self.server.clone(),
                buffer_id,
                method: method.into(),
                at: Some(cursor),
                params: Map::new(),
                channel: channel.into(),
            };
            extension::ask(ctx.dispatch(), window_id, ask);
        }
    }

    /// Takes the window's panel away.
    fn put_away(&mut self, window_id: WindowId, ctx: &mut dyn ExecutionContext) {
        self.asked.remove(&window_id);
        if let Some(handle) = self.panels.remove(&window_id)
            && let Some(mut window) = ctx.window(window_id)
        {
            window.remove_widget(handle.id());
        }
    }

    pub(crate) fn on_server_answered(
        &mut self,
        answered: &Answered,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let window_id = answered.window_id;
        let asked = self.asked.get(&window_id).copied();
        let Some((buffer_id, version, cursor)) = asked else { return Ok(()) };
        if (answered.buffer_id, answered.asked_at, answered.at)
            != (buffer_id, version, Some(cursor))
        {
            return Ok(());
        }
        let result = match &answered.result {
            Ok(result) => result,
            Err(failed) => {
                tracing::debug!(channel = answered.channel, "no goals: {failed}");
                return Ok(());
            }
        };
        let Some(shown) = Shown::of(&answered.channel, result) else { return Ok(()) };
        let Some(&handle) = self.panels.get(&window_id) else { return Ok(()) };
        if let Some(mut window) = ctx.window(window_id) {
            window.with_render(handle, move |panel| panel.show(shown));
        }
        Ok(())
    }
}

/// The buffer the window shows, its version, and the primary cursor.
pub(crate) fn cursor_of(
    window_id: WindowId,
    ctx: &mut dyn ExecutionContext,
) -> Option<(BufferId, u64, usize)> {
    let window = ctx.window(window_id)?;
    let buffer_id = window.active_buffer_id()?;
    let selection = window.main_ref::<Editor>()?.document.selection().clone();
    let buffer = ctx.buffers().get(buffer_id)?;
    let buffer = buffer.read();
    let cursor = selection.primary().cursor(buffer.rope.slice(..));
    Some((buffer_id, buffer.history.mutation_epoch(), cursor))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn goals_are_read_from_the_rendered_markdown_and_the_expected_type_from_the_goal() {
        let goals = json!({ "goals": ["⊢ p"], "rendered": "```lean\n⊢ p\n```" });
        let expected = json!({ "goal": "⊢ Nat", "range": {} });

        assert_eq!(Shown::of(GOALS, &goals), Some(Shown::Goals(Some("```lean\n⊢ p\n```".into()))));
        assert_eq!(Shown::of(EXPECTED, &expected), Some(Shown::Expected(Some("⊢ Nat".into()))));
        assert_eq!(Shown::of(GOALS, &Value::Null), Some(Shown::Goals(None)), "outside a tactic");
        assert_eq!(Shown::of("someone.else", &goals), None);
    }

    #[test]
    fn the_panel_shows_what_it_was_told_and_says_so_when_there_is_nothing() {
        let mut panel = GoalPanel::default();

        panel.show(Shown::Goals(Some("```lean\n⊢ p\n```".into())));
        panel.show(Shown::Expected(Some("⊢ Nat".into())));
        assert_eq!(
            panel.markdown,
            "**Goals**\n\n```lean\n⊢ p\n```\n\n**Expected type**\n\n```lean\n⊢ Nat\n```"
        );

        panel.show(Shown::Goals(None));
        panel.show(Shown::Expected(None));
        assert_eq!(panel.markdown, "*Nothing to prove here.*");
    }
}
