use keydo_core::plugin::deps::ratatui::style::Style;

use super::*;

#[test]
fn deadlines_skip_late_frames_and_wrap_without_drift() {
    let mut elapsed = Duration::ZERO;
    for expected in 0..FRAMES {
        let (frame, delay) = sample(elapsed);
        assert_eq!(frame, expected);
        assert_eq!(sample(elapsed + delay - Duration::from_nanos(1)).0, expected);
        elapsed += delay;
    }
    assert_eq!(elapsed, Duration::from_secs(10));
    assert_eq!(sample(elapsed), sample(Duration::ZERO));
    assert_eq!(sample(Duration::from_millis(12_750)).0, 66);
}

#[test]
fn indexed_colors_stay_in_the_terminal_palette() {
    let tones = Tones { shadow: Color::DarkGray, face: Color::Magenta, highlight: Color::White };
    let ramp = tones.ramp();
    assert_eq!(ramp[38], tones.shadow);
    assert_eq!(ramp[178], tones.face);
    assert_eq!(ramp[255], tones.highlight);
}

#[test]
fn themes_with_only_a_header_can_still_shade_the_logo() {
    let mut theme = Theme::default();
    theme.set(ui::SPLASH_HEADER, Style::default().fg(Color::Magenta));
    assert_eq!(Tones::from_theme(&theme).highlight, Color::Magenta, "no text color to light it");
    theme.set(ui::SELECTION_PRIMARY, Style::default().bg(Color::DarkGray));
    theme.set(ui::TEXT, Style::default().fg(Color::White));
    let tones = Tones::from_theme(&theme);
    assert_eq!(tones.shadow, Color::DarkGray);
    assert_eq!(tones.face, Color::Magenta);
    assert_eq!(tones.highlight, Color::White);

    theme.set(ui::SPLASH_SHADOW, Style::default().fg(Color::Blue));
    theme.set(ui::SPLASH_HIGHLIGHT, Style::default().fg(Color::Cyan));
    let tones = Tones::from_theme(&theme);
    assert_eq!(tones.shadow, Color::Blue);
    assert_eq!(tones.highlight, Color::Cyan);
}

#[test]
fn logo_sizes_keep_the_aspect_ratio_and_fit() {
    let size = |width, height| logo_size(Size::new(width, height), false);
    assert_eq!(size(200, 60), Some(Size::new(WIDTH, HEIGHT)));
    assert_eq!(size(39, 60), Some(Size::new(39, 6)));
    assert_eq!(size(200, 6), Some(Size::new(39, 6)));
    assert_eq!(size(MIN_WIDTH - 1, 60), None);
    for width in MIN_WIDTH..100 {
        for height in 4..20 {
            let logo = size(width, height).expect("a legible logo");
            assert!(logo.width <= width && logo.height <= height);
        }
    }
}

#[test]
fn full_size_frames_are_drawn_unchanged() {
    let tilt = TILT.as_ref().expect("tilt frames");
    let frame = &tilt.bytes[..tilt.frame_bytes()];
    for (index, &[dots, light]) in frame.as_chunks::<2>().0.iter().enumerate() {
        let (col, row) = (index as i32 % i32::from(WIDTH), index as i32 / i32::from(WIDTH));
        assert_eq!(tilt.cell(0, WIDTH, col, row), (dots != 0).then_some((dots, light)));
    }
}

#[test]
fn a_logo_with_a_backdrop_leaves_room_beneath_it() {
    let size = |width, height| logo_size(Size::new(width, height), true);
    assert_eq!(size(200, HEIGHT + BACKDROP_BELOW + 1), Some(Size::new(WIDTH, HEIGHT)));
    assert!(size(200, HEIGHT + BACKDROP_BELOW).expect("a smaller logo").height < HEIGHT);
}

#[test]
fn the_backdrop_is_solid_behind_every_letter() {
    let tilt = TILT.as_ref().expect("tilt frames");
    let backdrop = BACKDROP.as_ref().expect("backdrop frames");
    for frame in 0..FRAMES {
        for row in 0..i32::from(HEIGHT) {
            for col in 0..i32::from(WIDTH) {
                if tilt.cell(frame, WIDTH, col, row).is_some() {
                    let behind = backdrop.cell(frame, WIDTH, col, row);
                    assert_eq!(behind, Some((0xff, SOLID)), "frame {frame}, {col},{row}");
                }
            }
        }
    }
}

#[test]
fn quarter_blocks_match_the_dots_they_replace() {
    assert_eq!([0x00, 0x03, 0x18, 0x44, 0xa0, 0xff].map(quarters), [' ', '▘', '▝', '▖', '▗', '█']);
}
