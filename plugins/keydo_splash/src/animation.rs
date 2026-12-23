use std::sync::LazyLock;
use std::time::Duration;
use std::time::Instant;

use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::dispatch::Timer;
use keydo_core::event::Event;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Position;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::layout::Size;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::theme::Theme;
use keydo_core::theme::ui;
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
/// How far past a full-size logo the backdrop reaches, in cells.
const BACKDROP_LEFT: u16 = 5;
const BACKDROP_RIGHT: u16 = 4;
const BACKDROP_ABOVE: u16 = 4;
const BACKDROP_BELOW: u16 = 3;
/// The light of a backdrop cell drawn in blocks. The others are loose dots.
const SOLID: u8 = 255;
/// The blocks for each set of filled quarters: top left, top right, bottom left, bottom right.
const QUARTERS: [char; 16] =
    [' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛', '▗', '▚', '▐', '▜', '▄', '▙', '▟', '█'];

static TILT: LazyLock<Option<Clip>> = LazyLock::new(|| {
    let bytes = include_bytes!("../assets/tilt.zlib");
    Clip { left: 0, above: 0, width: WIDTH, height: HEIGHT, bytes: Vec::new() }.inflate(bytes)
});
static BACKDROP: LazyLock<Option<Clip>> = LazyLock::new(|| {
    let bytes = include_bytes!("../assets/backdrop.zlib");
    let width = BACKDROP_LEFT + WIDTH + BACKDROP_RIGHT;
    let height = BACKDROP_ABOVE + HEIGHT + BACKDROP_BELOW;
    Clip { left: BACKDROP_LEFT, above: BACKDROP_ABOVE, width, height, bytes: Vec::new() }
        .inflate(bytes)
});

/// Frames of cells, each a Braille dot mask and its light.
struct Clip {
    /// How many cells the frames begin left of and above the logo.
    left: u16,
    above: u16,
    width: u16,
    height: u16,
    bytes: Vec<u8>,
}

impl Clip {
    fn inflate(self, compressed: &[u8]) -> Option<Self> {
        let size = self.frame_bytes() * FRAMES;
        let bytes = decompress_to_vec_zlib_with_limit(compressed, size).ok()?;
        (bytes.len() == size).then_some(Self { bytes, ..self })
    }

    fn frame_bytes(&self) -> usize {
        usize::from(self.width) * usize::from(self.height) * 2
    }

    /// The cells of a frame that show in `area`, scaled as the logo is to fill `logo`.
    fn cells(
        &self,
        frame: usize,
        logo: Rect,
        area: Rect,
    ) -> impl Iterator<Item = (Position, u8, u8)> {
        let scale = |cells: u16| i32::from(scaled(cells, logo.width));
        let rows = -scale(self.above)..scale(self.height - self.above);
        let cols = -scale(self.left)..scale(self.width - self.left);
        rows.flat_map(move |row| cols.clone().map(move |col| (col, row))).filter_map(
            move |(col, row)| {
                let x = u16::try_from(i32::from(logo.x) + col).ok()?;
                let y = u16::try_from(i32::from(logo.y) + row).ok()?;
                let position = Position::new(x, y);
                let (dots, light) =
                    area.contains(position).then(|| self.cell(frame, logo.width, col, row))??;
                Some((position, dots, light))
            },
        )
    }

    /// The dots and light of one cell when the logo is `width` cells wide, or `None` if it is
    /// blank. Cells count from the logo's corner.
    ///
    /// A dot is set when set source dots cover at least half of it.
    fn cell(&self, frame: usize, width: u16, col: i32, row: i32) -> Option<(u8, u8)> {
        let (mut dots, mut light, mut lit) = (0, 0, 0);
        for (y, bits) in (0..).zip(DOT_BITS) {
            for (x, bit) in (0..).zip(bits) {
                let (mut covered, mut dot_light) = (0, 0);
                for (source_y, tall) in overlaps(row * 4 + y, width) {
                    for (source_x, wide) in overlaps(col * 2 + x, width) {
                        if let Some(level) = self.dot(frame, source_x, source_y) {
                            covered += tall * wide;
                            dot_light += tall * wide * i32::from(level);
                        }
                    }
                }
                if covered * 2 >= i32::from(WIDTH).pow(2) {
                    dots |= bit;
                    lit += covered;
                    light += dot_light;
                }
            }
        }
        (dots != 0).then(|| (dots, (light / lit) as u8))
    }

    /// The light of a source dot, or `None` when it is unset or outside the frame.
    fn dot(&self, frame: usize, x: i32, y: i32) -> Option<u8> {
        let x = usize::try_from(x + i32::from(self.left) * 2).ok()?;
        let y = usize::try_from(y + i32::from(self.above) * 4).ok()?;
        if x >= usize::from(self.width) * 2 || y >= usize::from(self.height) * 4 {
            return None;
        }
        let cell = frame * self.frame_bytes() + (y / 4 * usize::from(self.width) + x / 2) * 2;
        let &[dots, light] = self.bytes.get(cell..cell + 2)? else { return None };
        (dots & DOT_BITS[y % 4][x % 2] != 0).then_some(light)
    }
}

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

    /// Draws the current frame scaled to `logo`, whose size must come from [`logo_size`], over a
    /// shape in the color `backdrop` that may reach past it within `area`.
    pub(super) fn draw(&self, logo: Rect, area: Rect, backdrop: Option<Color>, buf: &mut Buffer) {
        if let Some((color, clip)) = backdrop.zip(BACKDROP.as_ref()) {
            for (position, dots, light) in clip.cells(self.frame, logo, area) {
                let cell = &mut buf[position];
                match (light >= SOLID / 2, quarters(dots)) {
                    (true, '█') => cell.set_char(' ').set_bg(color),
                    (true, blocks) => cell.set_char(blocks).set_fg(color),
                    (false, _) => cell.set_char(braille(dots)).set_fg(color),
                };
            }
        }
        let Some(tilt) = TILT.as_ref() else { return };
        for (position, dots, light) in tilt.cells(self.frame, logo, area) {
            let cell = &mut buf[position];
            cell.set_char(braille(dots)).set_fg(self.ramp[usize::from(light)]);
            if let Some(color) = backdrop {
                cell.set_bg(color);
            }
        }
    }
}

fn braille(dots: u8) -> char {
    char::from_u32(0x2800 + u32::from(dots)).expect("Braille pattern")
}

/// The block that fills each quarter of a cell with a dot in it.
fn quarters(dots: u8) -> char {
    let filled = [0x03, 0x18, 0x44, 0xa0].map(|quarter| usize::from(dots & quarter != 0));
    QUARTERS[filled[0] | filled[1] << 1 | filled[2] << 2 | filled[3] << 3]
}

/// How many cells `cells` of the full-size logo's take when it is `width` wide.
fn scaled(cells: u16, width: u16) -> u16 {
    (cells * width).div_ceil(WIDTH)
}

/// The largest logo that fits `available`, or `None` when it would be illegible. One with a
/// backdrop leaves room for the shape beneath it and a blank row.
pub(super) fn logo_size(available: Size, backdrop: bool) -> Option<Size> {
    let below = |width| if backdrop { scaled(BACKDROP_BELOW, width) + 1 } else { 0 };
    let fits = |width: &u16| scaled(HEIGHT, *width) + below(*width) <= available.height;
    let width = (MIN_WIDTH..=available.width.min(WIDTH)).rev().find(fits)?;
    Some(Size::new(width, scaled(HEIGHT, width)))
}

/// The source dots under scaled dot `index` on one axis, and how much of it each covers.
///
/// Lengths are in units where a source dot is `width` long and a scaled dot is `WIDTH` long.
fn overlaps(index: i32, width: u16) -> impl Iterator<Item = (i32, i32)> {
    let (scaled, source) = (i32::from(WIDTH), i32::from(width));
    let (start, end) = (index * scaled, (index + 1) * scaled);
    (start.div_euclid(source)..=(end - 1).div_euclid(source))
        .map(move |dot| (dot, end.min((dot + 1) * source) - start.max(dot * source)))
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
        let face = theme.fg(ui::SPLASH_HEADER);
        let shade = |key| match theme.fg(key) {
            Color::Reset => face,
            color => color,
        };
        Self { shadow: shade(ui::SPLASH_SHADOW), face, highlight: shade(ui::SPLASH_HIGHLIGHT) }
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
