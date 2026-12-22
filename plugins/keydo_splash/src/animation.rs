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
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::theme::Theme;
use keydo_core::theme::scope;
use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;

use super::SplashWidget;

pub(super) const WIDTH: u16 = 78;
pub(super) const HEIGHT: u16 = 12;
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

    pub(super) fn draw(&self, area: Rect, buf: &mut Buffer) {
        let Some(bytes) = TILT.as_ref() else { return };
        let start = self.frame * FRAME_BYTES;
        let frame = &bytes[start..start + FRAME_BYTES];
        let left = area.x + (area.width - WIDTH) / 2;
        for (row, line) in frame.chunks_exact(2 * usize::from(WIDTH)).enumerate() {
            for (col, pair) in line.as_chunks::<2>().0.iter().enumerate() {
                let [dots, light] = *pair;
                if dots != 0 {
                    let glyph = char::from_u32(0x2800 + u32::from(dots)).expect("Braille pattern");
                    buf[(left + col as u16, area.y + row as u16)]
                        .set_char(glyph)
                        .set_fg(self.ramp[usize::from(light)]);
                }
            }
        }
    }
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
        let face = theme
            .get(scope::UI_SPLASH_HEADER)
            .fg
            .or(theme.get(scope::UI_TEXT).fg)
            .unwrap_or(Color::Reset);
        let shadow = theme
            .try_get_exact(scope::UI_SPLASH_SHADOW)
            .and_then(|style| style.fg)
            .or_else(|| theme.get(scope::UI_SELECTION_PRIMARY).bg)
            .unwrap_or(face);
        let highlight = theme
            .try_get_exact(scope::UI_SPLASH_HIGHLIGHT)
            .and_then(|style| style.fg)
            .or_else(|| theme.get(scope::UI_TEXT).fg)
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
