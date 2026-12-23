# Keydo tilt

The splash embeds `tilt.zlib`. It contains 240 row-major frames of 78 × 12 terminal cells.
Each cell stores a Braille dot mask followed by one byte of light intensity. A zero mask
leaves the cell untouched. The widget inflates the animation once and plays it at 24 fps.
It scales each frame down when the window is too small for the full size, and shows plain
text when the logo would be narrower than 26 cells.

`backdrop.zlib` holds the ragged shape drawn behind the logo in themes that set
`ui.splash.backdrop`: 240 frames of 87 × 19 cells in the same format, starting 5 cells left of
the logo and 4 above it. A cell whose light is 255 is drawn in blocks and one whose light is 0
in loose dots.

The active theme supplies the foregrounds of `ui.splash.shadow`, `ui.splash.header` and
`ui.splash.highlight`. Missing shadow and highlight colors use the
primary selection background and text foreground, respectively, then the header
color. The header falls back to `ui.text`. RGB themes interpolate colors. Indexed themes
use the nearest endpoint.

To regenerate the asset from the repository root on macOS, run

```sh
uv run --script plugins/keydo_splash/assets/bake.py "/System/Library/Fonts/Supplemental/Arial Black.ttf"
```

Then regenerate the backdrop, which is grown from the letters in `tilt.zlib`, with

```sh
uv run --script plugins/keydo_splash/assets/backdrop.py
```

Only regeneration needs Python and a local copy of Arial Black. The letter adjustments
depend on that font and the canvas dimensions. The generator opens the lower gap of the
“e” and keeps at least 11 dots clear inside its upper loop. It uses neighboring frames
to choose which dots to clear so the opening follows the tilt.
