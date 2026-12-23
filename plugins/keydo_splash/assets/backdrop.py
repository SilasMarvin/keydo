# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.5.5", "scipy==1.18.1"]
# ///
"""Bake the ragged shape drawn behind the tilt in `ui.splash.backdrop`."""

import math
import zlib
from pathlib import Path

import numpy as np
from scipy.ndimage import distance_transform_edt, uniform_filter

FRAMES, WIDTH, HEIGHT = 240, 78, 12
# Cells of canvas around the logo, cropped to what is drawn.
PAD_X, PAD_Y = 38, 7
CANVAS = ((HEIGHT + 2 * PAD_Y) * 4, (WIDTH + 2 * PAD_X) * 2)
MASKS = np.array([[1, 8], [2, 16], [4, 32], [64, 128]], dtype="uint8")
# In dots: solid margin around the letters, width of the crumbling edge, and swell.
MARGIN, EDGE, SWELL = 6.5, 7.0, 0.8
# Noise as (feature size, seed, drift radius, turns, phase, strength in dots).
NOISE = [(20, 2, 1.82, 1, 0, 1.95), (9, 102, 1.17, 1, 2, 0.78), (3, 3, 0.65, -1, 4, 0.39)]


def smooth(field, radius, mode):
    size = (2 * radius + 1, 2 * int(radius * 1.35) + 1)
    return uniform_filter(uniform_filter(field, size, mode=mode), size, mode=mode)


def texture(feature, seed):
    n = 256
    noise = np.random.default_rng(seed).normal(size=(n, n))
    k = np.fft.fftfreq(n) * n
    keep = np.exp(-2 * (k[:, None] ** 2 + k[None] ** 2) * (feature / n) ** 2)
    noise = np.fft.ifft2(np.fft.fft2(noise) * keep).real
    return noise / noise.std()


def drift(noise, radius, angle):
    # Moving around a circle returns the noise to where the loop began.
    y, x = radius * math.sin(angle), radius * math.cos(angle)
    top, left = math.floor(y), math.floor(x)
    fy, fx = y - top, x - left
    rows, cols = (np.arange(n) for n in CANVAS)

    def at(dy, dx):
        return noise[np.ix_((rows + top + dy) % 256, (cols + left + dx) % 256)]

    upper = at(0, 0) * (1 - fx) + at(0, 1) * fx
    lower = at(1, 0) * (1 - fx) + at(1, 1) * fx
    return upper * (1 - fy) + lower * fy


def main():
    assets = Path(__file__).parent
    tilt = np.frombuffer(zlib.decompress((assets / "tilt.zlib").read_bytes()), "uint8")
    masks = np.bitwise_or.reduce(tilt.reshape(FRAMES, HEIGHT, WIDTH, 2)[..., 0])
    masks = np.pad(masks, ((PAD_Y, PAD_Y), (PAD_X, PAD_X)))
    letters = ((masks[:, None, :, None] & MASKS[None, :, None, :]) > 0).reshape(CANVAS)
    cells = np.repeat(np.repeat(masks > 0, 4, 0), 2, 1)

    # Fill the notches between letters, then measure outward from the result.
    distance = distance_transform_edt(~letters)
    distance = distance_transform_edt(distance_transform_edt(distance <= 9) <= 9)
    distance = smooth(distance, 2, "nearest")
    behind = np.where(cells, 1, (smooth(cells.astype(float), 3, "constant") * 2.2).clip(0, 1))
    below = (np.arange(CANVAS[0]) + 0.5) / 4 - PAD_Y - HEIGHT
    floor = ((below - 1.5) / 2.5).clip(0, 1)[:, None] * 3

    grain = np.random.default_rng(7).random(CANVAS)
    block_grain = np.random.default_rng(8).random((CANVAS[0] // 2, CANVAS[1]))
    textures = [texture(feature, seed) for feature, seed, *_ in NOISE]
    frames = []
    for index in range(FRAMES):
        phase = math.tau * index / FRAMES
        warp = sum(
            strength * drift(noise, radius, turns * (phase + offset)).clip(-1.9, 1.9)
            for noise, (_, _, radius, turns, offset, strength) in zip(textures, NOISE)
        )
        swell = SWELL * (0.5 - 0.5 * math.cos(phase))
        # Zero is solid, blocks thin out by one, and loose dots go on past it.
        edge = ((distance + warp - MARGIN - swell) / EDGE + floor).clip(0, 3) * (1 - behind)
        blocks = edge.reshape(-1, 2, CANVAS[1]).mean(1)
        blocks = block_grain < (1 - (blocks - 0.04) / 0.96).clip(0, 1) ** 1.5
        blocks = np.repeat(blocks, 2, 0)
        dots = grain < (1 - (edge - 0.12) / 1.5).clip(0, 1) ** 1.4
        blocks, dots = (
            (bits.reshape(-1, 4, CANVAS[1] // 2, 2) * MASKS[None, :, None, :]).sum((1, 3))
            for bits in (blocks, dots)
        )
        solid = blocks > 0
        frames.append(np.stack((np.where(solid, blocks, dots), solid * 255), axis=-1))

    frames = np.array(frames, "uint8")
    drawn = (frames[..., 0] > 0).any(0)
    rows, cols = np.nonzero(drawn.any(1))[0], np.nonzero(drawn.any(0))[0]
    frames = frames[:, rows[0] : rows[-1] + 1, cols[0] : cols[-1] + 1]
    (assets / "backdrop.zlib").write_bytes(zlib.compress(frames.tobytes(), 9))
    print(
        f"{frames.shape[2]} x {frames.shape[1]} cells, starting {PAD_X - cols[0]} left of "
        f"the logo and {PAD_Y - rows[0]} above it"
    )


if __name__ == "__main__":
    main()
