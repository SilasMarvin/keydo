use std::sync::LazyLock;
use std::time::Duration;
use std::time::Instant;

use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::dispatch::Timer;
use keydo_core::event::Event;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::layout::Size;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::theme::Theme;
use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;

use super::SplashWidget;

const WIDTH: u16 = 78;
const HEIGHT: u16 = 12;
/// The narrowest logo whose letters stay legible.
const MIN_WIDTH: u16 = 26;
/// The bit of each dot in a Braille cell, by row then column.
const DOT_BITS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
const FPS: u128 = 24;
const FRAMES: usize = 240;
const FRAME_BYTES: usize = WIDTH as usize * HEIGHT as usize * 2;
const SIZE: usize = FRAME_BYTES * FRAMES;

static TILT: LazyLock<Option<Vec<u8>>> = LazyLock::new(|| {
    decompress_to_vec_zlib_with_limit(include_bytes!("../assets/tilt.zlib"), SIZE)
        .ok()
        .filter(|bytes| bytes.len() == SIZE)
});

struct FrameDue;

impl Event for FrameDue {
    type Scope = InWindow;
    type Payload = ();
}

pub(super) struct Animation {
    start: Instant,
    frame: usize,
    pending: Option<Timer>,
    tones: Tones,
    ramp: [Color; 256],
}

impl Animation {
    pub(super) fn settle(
        slot: &mut Option<Self>,
        ctx: &mut CtxMut<'_, Of<SplashWidget>>,
        fits: bool,
    ) {
        let handle = ctx.handle();
        if !fits || TILT.is_none() {
            if slot.take().is_some() {
                ctx.off::<FrameDue>(handle);
            }
            return;
        }

        let tones = Tones::from_theme(ctx.runtime().theme());
        let animation = slot.get_or_insert_with(|| {
            ctx.on::<FrameDue>().target(handle).call(|splash, _, _| {
                if let Some(animation) = &mut splash.animation {
                    animation.pending = None;
                }
                Ok(())
            });
            Self { start: Instant::now(), frame: 0, pending: None, tones, ramp: tones.ramp() }
        });
        if tones != animation.tones {
            animation.tones = tones;
            animation.ramp = tones.ramp();
        }

        if animation.pending.is_none() {
            let (frame, delay) = sample(animation.start.elapsed());
            animation.frame = frame;
            animation.pending = Some(ctx.dispatch().dispatch_event_in_after::<FrameDue>(
                ctx.window_id(),
                delay,
                (),
            ));
        }
    }

    /// Draws the current frame scaled to `area`, whose size must come from [`logo_size`].
    pub(super) fn draw(&self, area: Rect, buf: &mut Buffer) {
        let Some(bytes) = TILT.as_ref() else { return };
        let start = self.frame * FRAME_BYTES;
        let frame = &bytes[start..start + FRAME_BYTES];
        for row in 0..area.height {
            for col in 0..area.width {
                if let Some((glyph, light)) = scaled_cell(frame, area.width, col, row) {
                    buf[(area.x + col, area.y + row)]
                        .set_char(glyph)
                        .set_fg(self.ramp[usize::from(light)]);
                }
            }
        }
    }
}

/// The largest logo that fits `available`, or `None` when it would be illegible.
pub(super) fn logo_size(available: Size) -> Option<Size> {
    let width = available.width.min(available.height.min(HEIGHT) * WIDTH / HEIGHT).min(WIDTH);
    (width >= MIN_WIDTH).then(|| Size::new(width, (width * HEIGHT).div_ceil(WIDTH)))
}

/// The glyph and light of one cell of `frame` scaled to `width` cells, or `None` if it is blank.
///
/// A dot is set when set source dots cover at least half of it.
fn scaled_cell(frame: &[u8], width: u16, col: u16, row: u16) -> Option<(char, u8)> {
    let (mut dots, mut light, mut lit) = (0, 0, 0);
    for (y, bits) in DOT_BITS.iter().enumerate() {
        for (x, bit) in bits.iter().enumerate() {
            let (mut covered, mut dot_light) = (0, 0);
            for (source_y, tall) in overlaps(usize::from(row) * 4 + y, width) {
                for (source_x, wide) in overlaps(usize::from(col) * 2 + x, width) {
                    if let Some(level) = source_dot(frame, source_x, source_y) {
                        covered += tall * wide;
                        dot_light += tall * wide * usize::from(level);
                    }
                }
            }
            if covered * 2 >= usize::from(WIDTH).pow(2) {
                dots |= bit;
                lit += covered;
                light += dot_light;
            }
        }
    }
    let glyph = char::from_u32(0x2800 + u32::from(dots)).expect("Braille pattern");
    (dots != 0).then(|| (glyph, (light / lit) as u8))
}

/// The source dots under scaled dot `index` on one axis, and how much of it each covers.
///
/// Lengths are in units where a source dot is `width` long and a scaled dot is `WIDTH` long.
fn overlaps(index: usize, width: u16) -> impl Iterator<Item = (usize, usize)> {
    let (scaled, source) = (usize::from(WIDTH), usize::from(width));
    let (start, end) = (index * scaled, (index + 1) * scaled);
    (start / source..end.div_ceil(source))
        .map(move |dot| (dot, end.min((dot + 1) * source) - start.max(dot * source)))
}

/// The light of a source dot, or `None` when it is unset or past the bottom of the frame.
fn source_dot(frame: &[u8], x: usize, y: usize) -> Option<u8> {
    let cell = (y / 4 * usize::from(WIDTH) + x / 2) * 2;
    let &[dots, light] = frame.get(cell..cell + 2)? else { return None };
    (dots & DOT_BITS[y % 4][x % 2] != 0).then_some(light)
}

// Anchor deadlines to the start so delayed draws skip frames without slowing the loop.
fn sample(elapsed: Duration) -> (usize, Duration) {
    let phase = elapsed.as_nanos() * FPS;
    let frame = (phase / 1_000_000_000) % FRAMES as u128;
    let delay = (1_000_000_000 - phase % 1_000_000_000).div_ceil(FPS);
    (frame as usize, Duration::from_nanos(delay as u64))
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Tones {
    shadow: Color,
    face: Color,
    highlight: Color,
}

impl Tones {
    fn from_theme(theme: &Theme) -> Self {
        let face =
            theme.get("ui.splash.header").fg.or(theme.get("ui.text").fg).unwrap_or(Color::Reset);
        let shadow = theme
            .try_get_exact("ui.splash.shadow")
            .and_then(|style| style.fg)
            .or_else(|| theme.get("ui.selection.primary").bg)
            .unwrap_or(face);
        let highlight = theme
            .try_get_exact("ui.splash.highlight")
            .and_then(|style| style.fg)
            .or_else(|| theme.get("ui.text.focus").fg)
            .unwrap_or(face);
        Self { shadow, face, highlight }
    }

    fn ramp(self) -> [Color; 256] {
        let Self { shadow, face, highlight } = self;
        std::array::from_fn(|level| {
            let t = level as f32 / 255.0;
            if t < 0.42 {
                mix(shadow, face, 0.33 + 0.47 * ((t - 0.15) / 0.27).max(0.0))
            } else if t < 0.70 {
                mix(shadow, face, 0.8 + 0.2 * (t - 0.42) / 0.28)
            } else {
                mix(face, highlight, 0.8 * (t - 0.70) / 0.30)
            }
        })
    }
}

fn mix(from: Color, to: Color, t: f32) -> Color {
    match (from, to) {
        (Color::Rgb(r, g, b), Color::Rgb(x, y, z)) => {
            let channel =
                |a: u8, b: u8| (f32::from(a) * (1.0 - t) + f32::from(b) * t).round() as u8;
            Color::Rgb(channel(r, x), channel(g, y), channel(b, z))
        }
        _ if t < 0.5 => from,
        _ => to,
    }
}

#[cfg(test)]
mod tests;
