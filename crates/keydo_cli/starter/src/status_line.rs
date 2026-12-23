use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::theme::ui;
use keydo_status_line::Segment;
use keydo_status_line::StatusLinePlugin;
use keydo_status_line::accent_style;
use keydo_status_line::accent_text_style;
use keydo_status_line::bar_style;
use keydo_status_line::cursor_readout;
use keydo_status_line::file_name_text;
use keydo_status_line::mode_style;
use keydo_status_line::mode_text;
use keydo_status_line::modified_flag;
use keydo_status_line::pending_keys_text;

// These glyphs need a Nerd Font. Replace them with plain text if your terminal lacks one.
const SEP_RIGHT: &str = "\u{e0b0}";
const SEP_LEFT: &str = "\u{e0b2}";
const GIT_ICON: &str = "\u{e725}";
const ERROR_ICON: &str = "\u{f057}";
const WARNING_ICON: &str = "\u{f071}";
const INFO_ICON: &str = "\u{f05a}";
const HINT_ICON: &str = "\u{f0eb}";

/// Minimum width of the `row:col` readout, so it holds still as the digit count changes.
const POSITION_WIDTH: usize = 6;

/// A status line with Powerline separators and Nerd Font icons.
pub fn status_line() -> StatusLinePlugin {
    StatusLinePlugin::new()
        .left(mode())
        .left(file())
        .center(pending_keys())
        .right(diagnostics())
        .right(git_branch())
        .right(position())
        .right(percent())
}

/// A wedge that extends `block`'s background over `behind`'s.
fn separator(glyph: &'static str, block: Style, behind: Style) -> Span<'static> {
    Span::styled(glyph, Style { fg: block.bg, bg: behind.bg, ..Style::default() })
}

fn mode() -> Segment {
    Segment::new(|ctx| {
        let style = mode_style(ctx);
        let label = mode_text(ctx).to_uppercase();
        Some(Line::from(vec![
            Span::styled(format!(" {label} "), style),
            separator(SEP_RIGHT, style, bar_style(ctx)),
        ]))
    })
}

/// Renders nothing when no buffer is open, as on the splash screen.
fn file() -> Segment {
    Segment::new(|ctx| {
        let name = file_name_text(ctx)?;
        let mark = if modified_flag(ctx) { " [+]" } else { "" };
        Some(Line::from(format!(" {name}{mark} ")))
    })
}

fn pending_keys() -> Segment {
    Segment::new(|ctx| {
        let keys = pending_keys_text(ctx);
        (!keys.is_empty())
            .then(|| Line::from(Span::styled(keys, ctx.runtime().theme().get(ui::TEXT_MUTED))))
    })
}

fn diagnostics() -> Segment {
    Segment::new(|ctx| {
        let counts = keydo_lsp::diagnostic_counts(ctx);
        if counts.is_empty() {
            return None;
        }
        let theme = ctx.runtime().theme();
        let mut spans: Vec<Span<'_>> = [
            (counts.errors, ERROR_ICON, ui::ERROR),
            (counts.warnings, WARNING_ICON, ui::WARNING),
            (counts.infos, INFO_ICON, ui::INFO),
            (counts.hints, HINT_ICON, ui::HINT),
        ]
        .into_iter()
        .filter(|&(count, ..)| count > 0)
        .map(|(count, icon, key)| {
            Span::styled(format!(" {icon} {count}"), Style::default().fg(theme.fg(key)))
        })
        .collect();
        spans.push(Span::raw(" "));
        Some(Line::from(spans))
    })
}

fn git_branch() -> Segment {
    Segment::new(|ctx| {
        let branch = keydo_git::branch_text(ctx)?;
        let style = accent_text_style(ctx);
        Some(Line::from(Span::styled(format!(" {GIT_ICON} {branch} "), style)))
    })
}

fn position() -> Segment {
    Segment::new(|ctx| {
        let cursor = cursor_readout(ctx)?;
        let accent = accent_style(ctx);
        let position = format!("{}:{}", cursor.row, cursor.col);
        Some(Line::from(vec![
            separator(SEP_LEFT, accent, bar_style(ctx)),
            Span::styled(format!(" {position:>POSITION_WIDTH$} "), accent),
        ]))
    })
}

fn percent() -> Segment {
    Segment::new(|ctx| {
        let percent = cursor_readout(ctx)?.position_percentage;
        Some(Line::from(Span::styled(format!("{percent:>3}% "), accent_style(ctx))))
    })
}
