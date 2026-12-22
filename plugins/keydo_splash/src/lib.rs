use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::keymap::BindingInvocation;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::plugin::deps::ratatui::layout::Layout;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::plugin::deps::ratatui::text::Text;
use keydo_core::plugin::deps::ratatui::widgets::Row;
use keydo_core::plugin::deps::ratatui::widgets::Table;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::register_mode;
use keydo_core::theme::scope;
use keydo_core::tui::widget::Focus;
use keydo_core::tui::widget::FocusEntry;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::Renderable;

mod animation;
#[cfg(test)]
mod tests;

use animation::Animation;

const MAX_ACTIONS: usize = 8;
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
impl Mode for Splash {
    const ID: &'static str = SPLASH_MODE_ID;
    const TITLE: &'static str = "Splash";
    const DESCRIPTION: &'static str = "Initial splash screen.";
    type Widget = SplashWidget;
}

register_mode!(Splash);

#[derive(Default)]
pub struct SplashWidget {
    animation: Option<Animation>,
    shortcuts: Option<Shortcuts>,
}

impl SplashWidget {
    pub fn new() -> Self {
        Self::default()
    }
}

struct Shortcuts {
    table: Table<'static>,
    width: u16,
    height: u16,
}

fn sort_shortcuts(actions: &mut [(Span<'_>, Span<'_>)]) {
    actions.sort_by(|(a, a_keys), (b, b_keys)| {
        b.width()
            .cmp(&a.width())
            .then_with(|| a.content.cmp(&b.content))
            .then_with(|| a_keys.content.cmp(&b_keys.content))
    });
}

impl Shortcuts {
    fn build(ctx: Ctx<'_, Of<SplashWidget>>) -> Self {
        let keybindings = ctx
            .keymaps()
            .build_trie_for_widget_and_mode::<SplashWidget>(&ModeId::new(SPLASH_MODE_ID))
            .flatten();
        let mut actions = Vec::new();
        for (chords, binding) in keybindings {
            let action = match binding {
                BindingInvocation::Action(invocation) => ctx.actions().get(&invocation.action()),
                _ => None,
            };
            let title = action.map(|a| a.metadata.title.as_str()).unwrap_or(INLINE_ACTION_TITLE);
            let keys = chords.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ");
            actions.push((Span::raw(title.to_owned()), Span::raw(keys)));
        }
        sort_shortcuts(&mut actions);
        actions.truncate(MAX_ACTIONS);
        let height = actions.len() as u16;
        let title_width = actions.iter().map(|(title, _)| title.width()).max().unwrap_or(0) as u16;
        let key_width = actions.iter().map(|(_, keys)| keys.width()).max().unwrap_or(0) as u16;
        let width = title_width.saturating_add(COLUMN_SPACING).saturating_add(key_width);
        let widths = [Constraint::Length(title_width), Constraint::Length(key_width)];
        let rows = actions.into_iter().map(|(title, keys)| Row::new([title, keys]));
        let table = Table::new(rows, widths).column_spacing(COLUMN_SPACING);
        Self { table, width, height }
    }

    fn fits_animation(&self, area: Rect) -> bool {
        area.width >= animation::WIDTH && area.height >= animation::HEIGHT + 2 + self.height
    }
}

impl Renderable for SplashWidget {
    type Mount = Focus;

    fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
        let shortcuts = self.shortcuts.get_or_insert_with(|| Shortcuts::build(ctx.read_only()));
        let fits = ctx.area().is_some_and(|area| shortcuts.fits_animation(area));
        Animation::settle(&mut self.animation, ctx, fits);
    }

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        let Some(shortcuts) = &self.shortcuts else { return };
        if area.is_empty() {
            return;
        }

        let theme = ctx.runtime().theme();
        let animation = self.animation.as_ref().filter(|_| shortcuts.fits_animation(area));
        let available = area.height.saturating_sub(shortcuts.height);
        let fallback = animation.is_none().then(|| {
            let compact = Text::raw(HEADER_TEXT);
            if compact.width() <= usize::from(area.width)
                && compact.height() + 2 <= usize::from(available)
            {
                compact
            } else {
                Text::raw("Keydo")
            }
        });
        let height = fallback.as_ref().map_or(animation::HEIGHT, |text| text.height() as u16);
        let spare = available.saturating_sub(height);
        let tagline = spare >= 2 && usize::from(area.width) >= POSITIVE_TEXT.len();
        let gap = if tagline { (spare - 2).min(2) } else { 0 };
        let block = height + gap + u16::from(tagline);
        let header_height = (area.height / 2).max(block + 1).min(available);
        let [header, actions] =
            Layout::vertical([Constraint::Length(header_height), Constraint::Min(0)]).areas(area);
        let [logo, _, message] = Layout::vertical([
            Constraint::Length(height),
            Constraint::Length(gap),
            Constraint::Length(u16::from(tagline)),
        ])
        .areas(header.centered_vertically(Constraint::Length(block)));

        if let Some(animation) = animation {
            animation.draw(logo, buf);
        } else if let Some(text) = fallback {
            text.style(theme.get(scope::UI_SPLASH_HEADER)).centered().render(logo, buf);
        }
        if tagline {
            Line::styled(POSITIVE_TEXT, theme.get(scope::UI_SPLASH_POSITIVE))
                .centered()
                .render(message, buf);
        }
        let table = actions
            .centered(Constraint::Length(shortcuts.width), Constraint::Length(shortcuts.height));
        (&shortcuts.table).render(table, buf);
    }
}

impl Focusable for SplashWidget {}

pub fn build_splash_factory() -> FocusEntry {
    FocusEntry::new::<Splash>(SplashWidget::new())
}
