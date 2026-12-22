//! The goals at the cursor, in a sidebar docked to the right of each window showing a Lean file:
//! what is left to prove there, and the type the term there is expected to have.
//!
//! [`ToggleGoals`] puts the sidebar away in every window for the rest of the session, a window
//! opened meanwhile included, and brings it back; [`LeanPlugin::auto_open`] starts it put away.
//! It stays docked where there is nothing to prove, so moving in and out of a proof never shifts
//! the text.

use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::buffer::BufferId;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::CtxScope;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::style::Modifier;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::register_action;
use keydo_core::theme::scope;
use keydo_core::transaction::Assoc;
use keydo_core::transaction::ChangeSet;
use keydo_core::tui::markdown::FenceHighlighter;
use keydo_core::tui::markdown::Header;
use keydo_core::tui::popup::MarkdownPanel;
use keydo_core::tui::popup::PanelFrame;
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
use keydo_lsp::extension::Started;
use keydo_lsp::extension::Stopped;
use serde_json::Map;
use serde_json::Value;

use crate::LeanPlugin;

/// The channel goals are asked on, so the next ask withdraws the last.
const GOALS: &str = "keydo_lean.goals";
/// The same for the expected type.
const EXPECTED: &str = "keydo_lean.expected";
/// What the panel says where the server has nothing to show.
const NOTHING: &str = "Nothing to prove here.";
/// What the panel is drawn in, docked to the right of the text.
const FRAME: PanelFrame = PanelFrame::LeftRule;
/// Where the panel sits among a window's docked widgets.
const DOCK_PRIORITY: u8 = 50;

/// A buffer, its version and the primary cursor in it.
pub(crate) type At = (BufferId, u64, usize);

/// What the server said about the cursor, drawn as markdown.
#[derive(Debug, Default)]
pub struct GoalPanel {
    /// What `$/lean/plainGoal` said.
    goals: Outcome,
    /// What `$/lean/plainTermGoal` said.
    expected: Outcome,
    markdown: String,
}

impl GoalPanel {
    fn show(&mut self, question: Question, outcome: Outcome) {
        match question {
            Question::Goals => self.goals = outcome,
            Question::Expected => self.expected = outcome,
        }
        self.markdown = markdown(&self.goals, &self.expected);
    }

    /// Says neither question will be answered, and why.
    fn fail(&mut self, why: String) {
        self.show(Question::Goals, Outcome::Failed(why.clone()));
        self.show(Question::Expected, Outcome::Failed(why));
    }
}

/// The two questions the panel asks about the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Question {
    Goals,
    Expected,
}

impl Question {
    /// The question asked on `channel`, or `None` when the channel is not this plugin's.
    fn of(channel: &str) -> Option<Self> {
        match channel {
            GOALS => Some(Self::Goals),
            EXPECTED => Some(Self::Expected),
            _ => None,
        }
    }

    /// What the server's answer to this question says.
    fn answer(self, result: &Value) -> Outcome {
        let field = match self {
            Self::Goals => "rendered",
            Self::Expected => "goal",
        };
        result[field].as_str().map_or(Outcome::Nothing, |text| Outcome::Said(text.to_string()))
    }
}

/// How one question was answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Outcome {
    /// Nothing to show there, such as goals outside a tactic block.
    #[default]
    Nothing,
    /// Goals as markdown, or an expected type as Lean.
    Said(String),
    /// The server could not answer, and why.
    Failed(String),
}

fn markdown(goals: &Outcome, expected: &Outcome) -> String {
    if let (Outcome::Failed(goals), Outcome::Failed(expected)) = (goals, expected)
        && goals == expected
    {
        return format!("*No goals: {goals}*");
    }
    let mut parts = Vec::new();
    match goals {
        Outcome::Nothing => {}
        Outcome::Said(goals) => parts.push(format!("**Goals**\n\n{goals}")),
        Outcome::Failed(why) => parts.push(format!("*No goals: {why}*")),
    }
    match expected {
        Outcome::Nothing => {}
        Outcome::Said(expected) => {
            parts.push(format!("**Expected type**\n\n```lean\n{expected}\n```"));
        }
        Outcome::Failed(why) => parts.push(format!("*No expected type: {why}*")),
    }
    parts.join("\n\n")
}

impl Renderable for GoalPanel {
    type Mount = RenderOnly;

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        let theme = ctx.runtime().theme();
        let highlight = FenceHighlighter::new(ctx.runtime().languages(), theme);
        let panel = MarkdownPanel::new(Header::Absent, &self.markdown).frame(FRAME).code_indent(0);
        panel.render(area, buf, theme, &highlight, None);
        if panel.is_empty() {
            let dim = theme
                .try_get(scope::UI_TEXT_MUTED)
                .unwrap_or(Style::new().add_modifier(Modifier::DIM));
            Line::styled(NOTHING, dim).render(FRAME.inner(area), buf);
        }
    }
}

pub struct ToggleGoals;

impl Action for ToggleGoals {
    const ID: &'static str = "keydo_lean.toggle_goals";
    const TITLE: &'static str = "Toggle Goals";
    const DESCRIPTION: &'static str =
        "Show or put away the goals sidebar in every window showing a Lean file.";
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
        self.windows.insert(ctx.window_id());
        if !self.is_lean(change.buffer_id, ctx.read_only()) {
            self.put_away(ctx);
            return Ok(());
        }
        if self.hidden {
            return Ok(());
        }
        let Some(buffer) = ctx.buffers().get(change.buffer_id) else { return Ok(()) };
        let cursor = change.selection.primary().cursor(buffer.read().rope().slice(..));
        self.ask_goals((change.buffer_id, change.version, cursor), ctx)
    }

    /// Puts the panel away in every window, or brings it back in each showing a Lean file.
    pub(crate) fn toggle_goals(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        self.hidden = !self.hidden;
        self.windows.insert(ctx.window_id());
        self.refresh_goals(None, &mut ctx.global_mut())
    }

    /// Rebuilds the panels for one buffer after a path change, or every panel after a toggle.
    pub(crate) fn refresh_goals(
        &mut self,
        buffer_id: Option<BufferId>,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        let windows: Vec<WindowId> = self.windows.iter().copied().collect();
        for window_id in windows {
            let Some(mut window) = ctx.window_by_id_mut(window_id) else { continue };
            if buffer_id.is_some() && window.active_buffer_id() != buffer_id {
                continue;
            }
            self.put_away(&mut window);
            if !self.hidden
                && let Some(at) = cursor_of(window.read_only())
                && self.is_lean(at.0, window.read_only())
            {
                self.ask_goals(at, &mut window)?;
            }
        }
        Ok(())
    }

    /// Docks the window's panel if it has none, and asks about `at`.
    pub(crate) fn ask_goals(
        &mut self,
        at: At,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let window_id = ctx.window_id();
        if !self.panels.contains_key(&window_id) {
            let panel = GoalPanel {
                markdown: markdown(&Outcome::Nothing, &Outcome::Nothing),
                ..GoalPanel::default()
            };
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
        let Some(question) = Question::of(&answered.channel) else { return Ok(()) };
        let outcome = match &answered.result {
            Ok(result) => question.answer(result),
            // Asked again once the server is told of the edit, so the panel keeps what it has.
            Err(AskFailed::Behind) => return Ok(()),
            Err(failed) => {
                tracing::debug!(channel = answered.channel, "no answer: {failed}");
                Outcome::Failed(failed.to_string())
            }
        };
        if let Some(&handle) = self.panels.get(&window_id) {
            ctx.reach(handle, move |panel| panel.show(question, outcome));
        }
        Ok(())
    }

    /// Forgets what windows showing the stopped server's buffers asked, whose answers will not
    /// come, and says so in their panels.
    pub(crate) fn forget_goals(&mut self, stopped: &Stopped, ctx: &mut CtxMut<'_, Global>) {
        let windows: Vec<WindowId> = self
            .asked
            .iter()
            .filter(|(_, at)| stopped.buffer_ids.contains(&at.0))
            .map(|(window_id, _)| *window_id)
            .collect();
        for window_id in windows {
            self.asked.remove(&window_id);
            let Some(&handle) = self.panels.get(&window_id) else { continue };
            let Some(mut window) = ctx.window_by_id_mut(window_id) else { continue };
            let why = format!("{} stopped", stopped.server);
            window.reach(handle, move |panel| panel.fail(why));
        }
    }

    /// Asks again in every window whose panel shows one of the started server's buffers.
    pub(crate) fn on_server_started(
        &mut self,
        started: &Started,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        if started.server != self.server {
            return Ok(());
        }
        let windows: Vec<WindowId> = self.panels.keys().copied().collect();
        for window_id in windows {
            let Some(mut window) = ctx.window_by_id_mut(window_id) else { continue };
            let Some(at) = cursor_of(window.read_only()) else { continue };
            if started.buffer_ids.contains(&at.0) {
                self.asked.remove(&window_id);
                self.ask_goals(at, &mut window)?;
            }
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

        assert_eq!(Question::of(GOALS), Some(Question::Goals));
        assert_eq!(Question::of("someone.else"), None);
        assert_eq!(Question::Goals.answer(&goals), Outcome::Said("```lean\n⊢ p\n```".into()));
        assert_eq!(Question::Expected.answer(&expected), Outcome::Said("⊢ Nat".into()));
        assert_eq!(Question::Goals.answer(&Value::Null), Outcome::Nothing, "outside a tactic");
    }

    #[test]
    fn the_panel_shows_what_it_was_told_and_says_so_when_there_is_nothing() {
        let mut panel = GoalPanel::default();

        panel.show(Question::Goals, Outcome::Said("```lean\n⊢ p\n```".into()));
        panel.show(Question::Expected, Outcome::Said("⊢ Nat".into()));
        assert_eq!(
            panel.markdown,
            "**Goals**\n\n```lean\n⊢ p\n```\n\n**Expected type**\n\n```lean\n⊢ Nat\n```"
        );

        panel.show(Question::Goals, Outcome::Nothing);
        panel.show(Question::Expected, Outcome::Nothing);
        assert_eq!(panel.markdown, "", "drawn as one dim line");
    }

    #[test]
    fn one_questions_answer_keeps_the_others_failure() {
        let mut panel = GoalPanel::default();

        panel.show(Question::Goals, Outcome::Failed("lean refused".into()));
        panel.show(Question::Expected, Outcome::Said("Nat".into()));
        assert_eq!(
            panel.markdown,
            "*No goals: lean refused*\n\n**Expected type**\n\n```lean\nNat\n```"
        );

        panel.fail("lean stopped".into());
        assert_eq!(panel.markdown, "*No goals: lean stopped*", "said once for both");
    }
}
