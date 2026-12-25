//! The screen a new window opens on in place of a scratch buffer: an animated logo, a tagline and
//! the keys bound in the [`Splash`] mode.
//!
//! It is not a plugin. Pass [`build_splash_factory`] to `EditorBuilder::with_splash_factory`, and
//! bind keys in [`Splash`] to give it shortcuts. It lists up to eight of them, and shows the name
//! in plain text instead of the logo when the window is too small.

use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::plugin::deps::ratatui::layout::Layout;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::layout::Size;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::plugin::deps::ratatui::widgets::Row;
use keydo_core::plugin::deps::ratatui::widgets::Table;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::register_mode;
use keydo_core::theme::ui;
use keydo_core::tui::widget::Focus;
use keydo_core::tui::widget::FocusEntry;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::Renderable;

mod animation;
#[cfg(test)]
mod tests;

use animation::Animation;

const MAX_ACTIONS: usize = 8;
const COLUMN_SPACING: u16 = 5;
/// The most rows a backdrop moves the tagline down by.
const BACKDROP_GAP: u16 = 3;

const HEADER_TEXT: &str = "Keydo";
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
            let title = binding.title_in(ctx.actions());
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

    /// The size of the logo above the tagline and shortcuts, if there is room for one.
    fn logo_size(&self, area: Rect) -> Option<Size> {
        let height = area.height.saturating_sub(self.height).saturating_sub(2);
        animation::logo_size(Size::new(area.width, height))
    }
}

impl Renderable for SplashWidget {
    type Mount = Focus;

    fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
        let shortcuts = self.shortcuts.get_or_insert_with(|| Shortcuts::build(ctx.read_only()));
        let fits = ctx.area().is_some_and(|area| shortcuts.logo_size(area).is_some());
        Animation::settle(&mut self.animation, ctx, fits);
    }

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        let Some(shortcuts) = &self.shortcuts else { return };
        if area.is_empty() {
            return;
        }

        let theme = ctx.runtime().theme();
        let backdrop = theme.get(ui::SPLASH_BACKDROP).bg.filter(|color| *color != Color::Reset);
        let animation = self.animation.as_ref().zip(shortcuts.logo_size(area));
        let available = area.height.saturating_sub(shortcuts.height);
        let height = animation.map_or(1, |(_, size)| size.height);
        let spare = available.saturating_sub(height);
        let tagline = spare >= 2 && usize::from(area.width) >= POSITIVE_TEXT.len();
        let gap = if tagline { (spare - 2).min(2) } else { 0 };
        let block = height + gap + u16::from(tagline);
        let header_height = (area.height / 2).max(block + 1).min(available);
        let [header, actions] =
            Layout::vertical([Constraint::Length(header_height), Constraint::Min(0)]).areas(area);
        let [logo, _, mut message] = Layout::vertical([
            Constraint::Length(height),
            Constraint::Length(gap),
            Constraint::Length(u16::from(tagline)),
        ])
        .areas(header.centered_vertically(Constraint::Length(block)));

        let table = actions
            .centered(Constraint::Length(shortcuts.width), Constraint::Length(shortcuts.height));
        if animation.is_some() && backdrop.is_some() {
            // Clears the shape, and stays a row above the shortcuts.
            message.y += table.y.saturating_sub(message.y + 2).min(BACKDROP_GAP);
        }

        if let Some((animation, size)) = animation {
            let bottom = if tagline { message.y } else { table.y };
            let area = Rect { height: bottom - area.y, ..area };
            let logo = logo.centered_horizontally(Constraint::Length(size.width));
            animation.draw(logo, area, backdrop, buf);
        } else {
            Line::styled(HEADER_TEXT, theme.get(ui::SPLASH_HEADER)).centered().render(logo, buf);
        }
        if tagline {
            Line::styled(POSITIVE_TEXT, theme.get(ui::SPLASH_POSITIVE))
                .centered()
                .render(message, buf);
        }
        (&shortcuts.table).render(table, buf);
    }
}

impl Focusable for SplashWidget {}

pub fn build_splash_factory() -> FocusEntry {
    FocusEntry::new::<Splash>(SplashWidget::new())
}
