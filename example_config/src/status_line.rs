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

const SEP_RIGHT: &str = "";
const SEP_LEFT: &str = "";
const GIT_ICON: &str = "";
const ERROR_ICON: &str = "";
const WARNING_ICON: &str = "";
const INFO_ICON: &str = "";
const HINT_ICON: &str = "";

/// Minimum width reserved for the `row:col` readout so its powerline wedge stays
/// put as the digit count changes, rather than jittering on every cursor move.
/// Short values get ≈2–3 spaces of left padding.
const POSITION_WIDTH: usize = 6;

/// A powerline separator glyph that carries `block`'s background as its
/// foreground over `behind`'s background — the trick that makes the wedge read
/// as a continuation of the block it borders.
fn separator(glyph: &'static str, block: Style, behind: Style) -> Span<'static> {
    Span::styled(glyph, Style { fg: block.bg, bg: behind.bg, ..Style::default() })
}

/// A status line with Powerline separators and Nerd Font icons.
pub fn fancy_status_line() -> StatusLinePlugin {
    let mode_block = Segment::new(|ctx| {
        let mode = mode_style(ctx);
        let section = bar_style(ctx);
        let label = mode_text(ctx).to_uppercase();
        Some(Line::from(vec![
            Span::styled(format!(" {label} "), mode),
            separator(SEP_RIGHT, mode, section),
        ]))
    });

    let file_block = Segment::new(|ctx| {
        let name = file_name_text(ctx)?;
        let section = bar_style(ctx);
        let mark = if modified_flag(ctx) { " [+]" } else { "" };
        Some(Line::from(vec![
            Span::styled(format!(" {name}{mark} "), section),
            separator(SEP_RIGHT, section, Style::default()),
        ]))
    });

    // Branch: plain accent-colored text on the bar — no background block of its
    // own, so it reads as part of the black bar rather than a separate segment.
    let git_block = Segment::new(|ctx| {
        let branch = keydo_git::branch_text(ctx)?;
        let style = accent_text_style(ctx);
        Some(Line::from(Span::styled(format!(" {GIT_ICON} {branch} "), style)))
    });

    // One count per severity, each in its own color; nothing on a clean buffer.
    let diagnostics_block = Segment::new(|ctx| {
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
    });

    let keys = Segment::new(|ctx| {
        let keys = pending_keys_text(ctx);
        (!keys.is_empty())
            .then(|| Line::from(Span::styled(keys, ctx.runtime().theme().get(ui::TEXT_MUTED))))
    });

    // Cursor position: an accent block whose powerline wedge rises out of the
    // bar. `row:col` is right-aligned to a minimum width so the wedge stays put
    // as the digit count changes.
    let position_block = Segment::new(|ctx| {
        let accent = accent_style(ctx);
        let cursor = cursor_readout(ctx)?;
        let position = format!("{}:{}", cursor.row, cursor.col);
        let position = format!(" {position:>POSITION_WIDTH$} ");
        Some(Line::from(vec![
            separator(SEP_LEFT, accent, bar_style(ctx)),
            Span::styled(position, accent),
        ]))
    });

    // How far the cursor sits through the document. Continues the accent cap to
    // the far-right edge — no wedge between it and the position block, which
    // shares its background — so the two read as one block.
    let percent_block = Segment::new(|ctx| {
        let accent = accent_style(ctx);
        let percent = cursor_readout(ctx)?.position_percentage;
        Some(Line::from(Span::styled(format!("{percent:>3}% "), accent)))
    });

    StatusLinePlugin::new()
        .left(mode_block)
        .left(file_block)
        .center(keys)
        .right(diagnostics_block)
        .right(git_block)
        .right(position_block)
        .right(percent_block)
}
