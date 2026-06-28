use keydo_core::keymap::BindingInvocation;
use keydo_core::mode::ModeId;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::plugin::deps::ratatui::layout::Direction;
use keydo_core::plugin::deps::ratatui::layout::Layout;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::text::Text;
use keydo_core::plugin::deps::ratatui::widgets::Cell;
use keydo_core::plugin::deps::ratatui::widgets::Row;
use keydo_core::plugin::deps::ratatui::widgets::Table;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::register_mode;
use keydo_core::tui::widget::CurrentWidgetRenderContext;
use keydo_core::tui::widget::FocusEntry;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::RenderContext;
use keydo_core::tui::widget::Renderable;

const INLINE_ACTION_TITLE: &str = "Inline Action";
const COLUMN_SPACING: u16 = 5;

const HEADER_TEXT: &str = r#":::    ::: :::::::::: :::   ::: :::::::::   ::::::::  
:+:   :+:  :+:        :+:   :+: :+:    :+: :+:    :+: 
+:+  +:+   +:+         +:+ +:+  +:+    +:+ +:+    +:+ 
+#++:++    +#++:++#     +#++:   +#+    +:+ +#+    +:+ 
+#+  +#+   +#+           +#+    +#+    +#+ +#+    +#+ 
#+#   #+#  #+#           #+#    #+#    #+# #+#    #+# 
###    ### ##########    ###    #########   ########  "#;
const POSITIVE_TEXT: &str = "[ build something awesome ]";

pub const SPLASH_MODE_ID: &str = "keydo_splash.splash";

pub struct Splash;
register_mode! {
    Splash {
        const ID: &'static str = SPLASH_MODE_ID;
        const TITLE: &'static str = "Splash";
        const DESCRIPTION: &'static str = "Initial splash screen.";
        type Widget = SplashWidget;
    }
}

pub struct SplashWidget {}

impl SplashWidget {
    pub fn new() -> Self {
        Self {}
    }
}

impl Renderable for SplashWidget {
    fn render(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        ctx: &RenderContext,
        _current_widget_context: CurrentWidgetRenderContext,
    ) {
        if area.width == 0 || area.height == 0 {
            return;
        }

        let keybindings = ctx
            .keymaps()
            .build_trie_for_widget_and_mode::<SplashWidget>(&ModeId::new(SPLASH_MODE_ID))
            .flatten();

        // (action title, keybinding)
        let mut actions: Vec<(&str, String)> = vec![];

        for (chords, binding) in keybindings {
            let maybe_registered_action = match binding {
                BindingInvocation::Action(action_invocation) => {
                    match ctx.actions.get(&action_invocation.action) {
                        Some(registered_action) => Some(registered_action),
                        None => None,
                    }
                }
                BindingInvocation::Inline(_) => None,
            };

            let keybinding =
                chords.into_iter().fold(String::new(), |acc, item| format!("{acc} {item}"));
            let title = maybe_registered_action
                .map(|action| action.metadata.title.as_str())
                .unwrap_or(INLINE_ACTION_TITLE);

            actions.push((title, keybinding));
        }
        actions.sort_by(|a, b| b.0.len().cmp(&a.0.len()));

        let outer_layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints(vec![Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(area);

        let header_section = outer_layout[0];
        let actions_section = outer_layout[1];

        let header_text = Text::styled(HEADER_TEXT, ctx.runtime().theme().get("ui.splash.header"));
        let positive_text =
            Text::styled(POSITIVE_TEXT, ctx.runtime().theme().get("ui.splash.positive"));
        let header_section_area = header_section.centered_vertically(Constraint::Length(
            header_text.lines.iter().count() as u16 + positive_text.lines.iter().count() as u16 + 2,
        ));
        let header_section_areas = Layout::vertical([
            Constraint::Length(header_text.lines.iter().count() as u16),
            Constraint::Length(2),
            Constraint::Length(positive_text.lines.iter().count() as u16),
        ])
        .split(header_section_area);
        header_text.centered().render(header_section_areas[0], buf);
        positive_text.centered().render(header_section_areas[2], buf);

        let total_actions = actions.len().min(8);
        let maybe_longest_action_name_length = actions
            .iter()
            .take(total_actions)
            .max_by(|a, b| a.0.len().cmp(&b.0.len()))
            .map(|x| x.0.len() as u16);
        let maybe_longest_keybinding_length = actions
            .iter()
            .take(total_actions)
            .max_by(|a, b| a.1.len().cmp(&b.1.len()))
            .map(|x| x.1.len() as u16);

        match (maybe_longest_action_name_length, maybe_longest_keybinding_length) {
            (Some(longest_action_name_length), Some(longest_action_keybinding_length)) => {
                let actions_area = actions_section.centered(
                    Constraint::Length(
                        longest_action_name_length
                            + COLUMN_SPACING
                            + longest_action_keybinding_length,
                    ),
                    Constraint::Length(total_actions as u16 * 2 - 1),
                );
                let widths = [
                    Constraint::Length(longest_action_name_length),
                    Constraint::Length(longest_action_keybinding_length),
                ];
                let action_rows = actions
                    .into_iter()
                    .map(|(action, binding)| Row::new([Cell::from(action), Cell::from(binding)]));

                let table = Table::new(action_rows, widths).column_spacing(5);
                table.render(actions_area, buf);
            }
            // Here when there are no actions to display
            _ => (),
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Focusable for SplashWidget {}

pub fn build_splash_factory() -> FocusEntry {
    FocusEntry::new(Box::new(SplashWidget::new()), ModeId::new(SPLASH_MODE_ID))
}
