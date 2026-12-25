use ratatui::buffer::Buffer as RBuffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::style::Style;

use super::*;
use crate::indent::IndentWidth;

fn indentation() -> Indentation {
    Indentation::spaces(IndentWidth::new(4).unwrap())
}

#[test]
fn fill_line_background_survives_text_and_fills_trailing_cells() {
    let cfg = EditorConfig::default();
    let theme = Theme::default();
    let area = Rect::new(0, 0, 5, 2);
    let mut surface = RBuffer::empty(area);
    let mut renderer =
        TextRenderer::new(&mut surface, &theme, &cfg, indentation(), Position::new(0, 0), area);

    renderer.fill_line_background(0, Style::new().bg(Color::Blue));
    // A syntax glyph carries only fg; the background must show through.
    renderer.draw_decoration_grapheme(
        Grapheme::new("x".into(), 0, renderer.tab_width),
        Style::new().fg(Color::Red),
        Position::new(0, 0),
    );

    assert_eq!(surface[(0, 0)].fg, Color::Red, "text fg wins");
    assert_eq!(surface[(0, 0)].bg, Color::Blue, "bg shows under text");
    assert_eq!(surface[(4, 0)].bg, Color::Blue, "trailing empty cell filled");
}

#[test]
fn a_decoration_grapheme_that_would_cross_the_viewport_edge_is_not_drawn() {
    let config = EditorConfig::default();
    let theme = Theme::default();
    let mut surface = RBuffer::empty(Rect::new(0, 0, 10, 1));
    surface.set_string(0, 0, "##########", Style::new());
    let viewport = Rect::new(0, 0, 5, 1);
    let mut renderer = TextRenderer::new(
        &mut surface,
        &theme,
        &config,
        indentation(),
        Position::new(0, 0),
        viewport,
    );

    let drawn = renderer.draw_decoration_grapheme(
        Grapheme::new("中".into(), 4, renderer.tab_width),
        Style::new(),
        Position::new(0, 4),
    );

    assert!(!drawn);
    let row: String = (0..10).map(|x| surface[(x, 0)].symbol()).collect();
    assert_eq!(row, "##########");
}
