//! The goals at the cursor, in a panel docked to the right of each window showing a Lean file:
//! what is left to prove there, and the type the term there is expected to have.

use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::buffer::BufferId;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::CtxScope;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::register_action;
use keydo_core::transaction::Assoc;
use keydo_core::transaction::ChangeSet;
use keydo_core::tui::markdown::FenceHighlighter;
use keydo_core::tui::markdown::Header;
use keydo_core::tui::popup::MarkdownPanel;
use keydo_core::tui::widget::DockPosition;
use keydo_core::tui::widget::RenderOnly;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::events::SelectionChange;
use keydo_core::window::WindowId;
use keydo_lsp::extension::Answered;
use keydo_lsp::extension::Ask;
use keydo_lsp::extension::AskFailed;
use keydo_lsp::extension::AskServer;
use serde_json::Map;
use serde_json::Value;

use crate::LeanPlugin;

/// The channel goals are asked on, so the next ask withdraws the last.
const GOALS: &str = "keydo_lean.goals";
/// The same for the expected type.
const EXPECTED: &str = "keydo_lean.expected";
/// Where the panel sits among a window's docked widgets.
const DOCK_PRIORITY: u8 = 50;

/// A buffer, its version and the primary cursor in it.
pub(crate) type At = (BufferId, u64, usize);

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
            Shown::Failed(failure) => {
                (self.goals, self.expected) = (None, None);
                self.markdown = format!("*No goals: {failure}*");
                return;
            }
        }
        self.markdown = markdown(self.goals.as_deref(), self.expected.as_deref());
    }
}

/// One answer's worth of the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Shown {
    Goals(Option<String>),
    Expected(Option<String>),
    /// The server could not answer.
    Failed(String),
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
    type Mount = RenderOnly;

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        let theme = ctx.runtime().theme();
        let highlight = FenceHighlighter::new(ctx.runtime().languages(), theme);
        MarkdownPanel::new(Header::Absent, &self.markdown)
            .render(area, buf, theme, &highlight, None);
    }
}

pub struct ToggleGoals;

impl Action for ToggleGoals {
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
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        if !self.is_lean(change.buffer_id, ctx.read_only()) {
            self.put_away(ctx);
            return Ok(());
        }
        if self.hidden.contains(&ctx.window_id()) {
            return Ok(());
        }
        let Some(buffer) = ctx.buffers().get(change.buffer_id) else { return Ok(()) };
        let cursor = change.selection.primary().cursor(buffer.read().rope().slice(..));
        self.ask_goals((change.buffer_id, change.version, cursor), ctx)
    }

    pub(crate) fn toggle_goals(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        if !self.hidden.remove(&ctx.window_id()) {
            self.hidden.insert(ctx.window_id());
            self.put_away(ctx);
            return Ok(());
        }
        match cursor_of(ctx.read_only()) {
            Some(at) if self.is_lean(at.0, ctx.read_only()) => self.ask_goals(at, ctx),
            _ => Ok(()),
        }
    }

    /// Docks the window's panel if it has none, and asks about `at`.
    pub(crate) fn ask_goals(
        &mut self,
        at: At,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let window_id = ctx.window_id();
        if !self.panels.contains_key(&window_id) {
            let panel = GoalPanel { markdown: markdown(None, None), ..GoalPanel::default() };
            let handle = ctx.add_docked_render_only(
                panel,
                DockPosition::Right,
                self.goal_width,
                DOCK_PRIORITY,
            );
            self.panels.insert(window_id, handle);
        }
        if self.asked.insert(window_id, at) == Some(at) {
            return Ok(());
        }
        for ask in self.goal_asks(at) {
            ctx.dispatch_action_here::<AskServer>(ask);
        }
        Ok(())
    }

    /// The goals and the expected type at `at`, as questions for the server.
    fn goal_asks(&self, (buffer_id, _, cursor): At) -> [Ask; 2] {
        [("$/lean/plainGoal", GOALS), ("$/lean/plainTermGoal", EXPECTED)].map(
            |(method, channel)| Ask {
                server: self.server.clone(),
                buffer_id,
                method: method.into(),
                at: Some(cursor),
                params: Map::new(),
                channel: channel.into(),
            },
        )
    }

    /// Asks again in every window that last asked about `buffer_id`, about its cursor in the
    /// buffer as it is now, carried through `changes` when an edit moved the text.
    pub(crate) fn ask_again<S: CtxScope>(
        &mut self,
        buffer_id: BufferId,
        changes: Option<&ChangeSet>,
        ctx: &CtxMut<'_, S>,
    ) {
        let Some(buffer) = ctx.buffers().get(buffer_id) else { return };
        let (epoch, len) = {
            let buffer = buffer.read();
            (buffer.history().mutation_epoch(), buffer.rope().len_chars())
        };
        let windows: Vec<(WindowId, usize)> = self
            .asked
            .iter()
            .filter(|(_, at)| at.0 == buffer_id)
            .map(|(window_id, at)| {
                let cursor = changes.map_or(at.2, |changes| changes.map_pos(at.2, Assoc::After));
                (*window_id, cursor.min(len))
            })
            .collect();
        for (window_id, cursor) in windows {
            let at = (buffer_id, epoch, cursor);
            self.asked.insert(window_id, at);
            for ask in self.goal_asks(at) {
                ctx.dispatch_action_in::<AskServer>(window_id, ask);
            }
        }
    }

    /// Takes the window's panel away.
    fn put_away(&mut self, ctx: &mut CtxMut<'_, InWindow>) {
        let window_id = ctx.window_id();
        self.asked.remove(&window_id);
        if let Some(handle) = self.panels.remove(&window_id) {
            ctx.remove_widget(handle);
        }
    }

    pub(crate) fn on_server_answered(
        &mut self,
        answered: &Answered,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let window_id = ctx.window_id();
        let Some(&(buffer_id, version, cursor)) = self.asked.get(&window_id) else {
            return Ok(());
        };
        if (answered.buffer_id, answered.asked_at, answered.at)
            != (buffer_id, version, Some(cursor))
        {
            return Ok(());
        }
        let shown = match &answered.result {
            Ok(result) => Shown::of(&answered.channel, result),
            // Asked again once the server is told of the edit, so the panel keeps what it has.
            Err(AskFailed::Behind) => None,
            Err(failed) => {
                tracing::debug!(channel = answered.channel, "no goals: {failed}");
                Shown::of(&answered.channel, &Value::Null)
                    .map(|_| Shown::Failed(failed.to_string()))
            }
        };
        let Some(shown) = shown else { return Ok(()) };
        if let Some(&handle) = self.panels.get(&window_id) {
            ctx.reach(handle, move |panel| panel.show(shown));
        }
        Ok(())
    }
}

/// The buffer the window's main editor shows, its version, and the primary cursor.
pub(crate) fn cursor_of(ctx: Ctx<'_, InWindow>) -> Option<At> {
    let editor = ctx.read_main::<Editor>()?;
    let document = editor.document();
    let buffer_id = ctx.active_buffer_id()?;
    let buffer = ctx.buffers().get(buffer_id)?;
    let buffer = buffer.read();
    let cursor = document.selection().primary().cursor(buffer.rope().slice(..));
    Some((buffer_id, buffer.history().mutation_epoch(), cursor))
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
