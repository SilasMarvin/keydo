# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.5.5", "scipy==1.18.1", "pillow==13.0.0"]
# ///
"""Bake the Arial Black tilt into pairs of Braille pattern and light intensity."""

import argparse
import math
import zlib
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont
from scipy.ndimage import (
    binary_dilation,
    distance_transform_edt,
    gaussian_filter,
    gaussian_filter1d,
    label,
    map_coordinates,
)

# Outline samples per dot, canvas dimensions in dots, and projection samples per dot.
SCALE, WIDTH, HEIGHT, SAMPLES = 5, 156, 48, 2
FRAMES = 240
MASKS = np.array([[1, 8], [2, 16], [4, 32], [64, 128]], dtype="uint8")


def wordmark(path):
    face = ImageFont.truetype(str(path), 240)
    glyphs = []
    for char in "Keydo":
        image = Image.new("L", (400, 420))
        ImageDraw.Draw(image).text((30, 0), char, fill=255, font=face)
        x0, _, x1, _ = image.getbbox()
        glyphs.append(image.crop((x0, 0, x1, 420)))
    spacing = 20
    line = Image.new(
        "L", (sum(g.width for g in glyphs) + (len(glyphs) - 1) * spacing, 420)
    )
    x = 0
    for g in glyphs:
        line.paste(g, (x, 0))
        x += g.width + spacing
    mark = line.crop(line.getbbox()).resize((138 * SCALE, 39 * SCALE))
    canvas = Image.new("L", (WIDTH * SCALE, HEIGHT * SCALE))
    canvas.paste(
        mark, ((WIDTH * SCALE - mark.width) // 2, (HEIGHT * SCALE - mark.height) // 2)
    )
    mask = np.array(canvas) > 128
    y, x = np.indices(mask.shape)
    field = distance_transform_edt(mask) - distance_transform_edt(~mask)
    # Expand the existing counter about its center, keeping its original profile.
    top = (x >= 247) & (x <= 296) & (y >= 80) & (y <= 114)
    lower = (x >= 243) & (x <= 330) & (y >= 122) & (y <= 156)
    for region, cx, cy, sx, sy in [
        (top, 271, 98, 1.055, 1.05),
        (lower, 274, 137, 1.04, 1.24),
    ]:
        sample = map_coordinates(
            field, [(y[region] - cy) / sy + cy, (x[region] - cx) / sx + cx], order=1
        )
        mask[region] &= sample > 0
    return mask


def surface(path):
    mask = wordmark(path)
    sdf = distance_transform_edt(mask) / SCALE - distance_transform_edt(~mask) / SCALE
    sdf = gaussian_filter(sdf, 0.43 * SCALE)
    gy, gx = np.gradient(sdf, 1 / SCALE)
    length = np.hypot(gx, gy).clip(0.001)
    gx /= length
    gy /= length
    # Round the edge of the extruded face using its signed distance field.
    bevel = 2.2
    half_depth = 4.8
    radial = np.clip(1 - sdf / bevel, 0, 1)
    nz = np.sqrt(1 - radial**2)
    z = half_depth - bevel + bevel * nz
    Y, X = np.indices(mask.shape)
    X = (X + 0.5) / SCALE - WIDTH / 2
    Y = (Y + 0.5) / SCALE - HEIGHT / 2
    ok = sdf > 0
    top = np.stack((X, Y, z, -gx * radial, -gy * radial, nz))[:, ok]
    edge = np.logical_and(sdf >= 0, sdf < 0.26)
    wall = []
    for depth in np.arange(-half_depth, half_depth, 0.25):
        if abs(depth) > half_depth - bevel + 0.12:
            continue
        wall.append(
            np.stack(
                (
                    X[edge] - sdf[edge] * gx[edge],
                    Y[edge] - sdf[edge] * gy[edge],
                    np.full(edge.sum(), depth),
                    -gx[edge],
                    -gy[edge],
                    np.zeros(edge.sum()),
                )
            )
        )
    pts = np.concatenate([top, *wall], axis=1)
    return pts.astype("f")


def frame(points, phase):
    x, y, z, nx, ny, nz = points
    # Rotate positions and normals together before projecting onto the terminal.
    yaw = -0.26 + 0.061 * np.sin(phase)
    pitch = 0.11 + 0.075 * np.cos(0.4) + 0.029 * np.sin(2 * phase)
    ca, sa, cb, sb = np.cos(yaw), np.sin(yaw), np.cos(pitch), np.sin(pitch)
    px = x * ca + z * sa
    pz = z * ca - x * sa
    py = y * cb - pz * sb
    depth = y * sb + pz * cb
    rx = nx * ca + nz * sa
    rz = nz * ca - nx * sa
    ry = ny * cb - rz * sb
    rz = ny * sb + rz * cb
    # A broad key light, narrow reflection and grazing reflection along the far edge
    lx = -0.31 + 0.39 * np.sin(0.1) + 0.045 * np.sin(phase)
    ly = -0.51
    lz = np.sqrt(max(0.04, 1 - lx**2 - ly**2))
    diff = np.maximum(0, lx * rx + ly * ry + lz * rz)
    shine = np.maximum(0, (diff + rz) / np.sqrt(2 + 2 * lz)).clip(0, 1) ** 24
    rim = (1 - np.maximum(rz, 0)) ** 2 * np.maximum(0, 0.8 * rx + 0.5 * ry)
    shade = (
        0.17
        + 0.58 * diff
        + 0.59 * shine
        + 0.65 * rim
        + 0.098 * np.sin(0.11 * x - 0.08 * y) * diff
    ).clip(0.145, 1)
    py -= (py.max() + py.min()) / 2
    px -= (px.max() + px.min()) / 2
    col = np.floor((px + WIDTH / 2) * SAMPLES).astype("i")
    row = np.floor((py + HEIGHT / 2) * SAMPLES).astype("i")
    ok = (col >= 0) & (col < WIDTH * SAMPLES) & (row >= 0) & (row < HEIGHT * SAMPLES)
    ids = (row * WIDTH * SAMPLES + col)[ok]
    # Pack depth above brightness so each subpixel retains the nearest sample.
    values = ((depth[ok] + 100) * 100).astype("i") * 256 + np.rint(
        shade[ok] * 255
    ).astype("i")
    buf = np.zeros(WIDTH * SAMPLES * SAMPLES * HEIGHT, dtype="i")
    np.maximum.at(buf, ids, values)
    brightness = (buf % 256).reshape(HEIGHT, SAMPLES, WIDTH, SAMPLES)
    occupied = brightness > 0
    count = occupied.sum((1, 3))
    dots = np.where(count >= 2, brightness.sum((1, 3)) / np.maximum(1, count), 0)
    cells = dots.reshape(HEIGHT // 4, 4, WIDTH // 2, 2)
    glyph = ((cells > 0) * MASKS[None, :, None, :]).sum((1, 3))
    light = cells.sum((1, 3)) / np.maximum(1, (cells > 0).sum((1, 3)))
    return np.stack((glyph, light), axis=-1).astype("uint8")


def dots(frames):
    bits = (frames[..., 0, None, None] & MASKS) > 0
    return bits.transpose(0, 1, 3, 2, 4).reshape(-1, HEIGHT, WIDTH)


def counter(bitmap):
    labels, n = label(~bitmap[10:42, 42:69])
    assert n == 2, "Expected only the exterior and the counter of the e"
    return np.argwhere(labels == 2) + [10, 42]


def refine_e(frames):
    # Close isolated pinholes before identifying the counter.
    for frame, mask in zip(frames, dots(frames)):
        regions, count = label(~mask[10:42, 42:69])
        for region in range(2, count + 1):
            pixels = np.argwhere(regions == region)
            if len(pixels) == 1:
                row, col = pixels[0] + [10, 42]
                frame[row // 4, col // 2, 0] |= MASKS[row % 4, col % 2]

    # Favor dots inside the counter in neighboring frames, wrapping around the loop.
    holes = [counter(bitmap) for bitmap in dots(frames)]
    openings = np.zeros((FRAMES, HEIGHT, WIDTH), bool)
    for area, hole in zip(openings, holes):
        area[tuple(hole.T)] = True
    support = gaussian_filter(
        openings.astype(float), (5, 0.78, 1.15), mode=("wrap", "constant", "constant")
    )
    centers = gaussian_filter1d(
        np.array([h.mean(axis=0) for h in holes]), 4, axis=0, mode="wrap"
    )
    Y, X = np.indices(openings.shape[1:])
    for frame, area, weight, (cy, cx) in zip(frames, openings, support, centers):
        score = weight - 0.065 * ((Y - cy) ** 2 + ((X - cx) / 1.72) ** 2)
        while area.sum() < 11:
            candidates = binary_dilation(area) & ~area
            y, x = np.unravel_index(
                np.argmax(np.where(candidates, score, -np.inf)), area.shape
            )
            frame[y // 4, x // 2, 0] &= ~MASKS[y % 4, x % 2]
            area[y, x] = True
        frame[frame[..., 0] == 0, 1] = 0

    for bitmap, hole in zip(dots(frames), holes):
        assert len(counter(bitmap)) == max(11, len(hole))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("font", type=Path, help="Path to Arial Black.ttf")
    parser.add_argument(
        "--output", type=Path, default=Path(__file__).with_name("tilt.zlib")
    )
    args = parser.parse_args()
    shape = surface(args.font)
    frames = np.array([frame(shape, math.tau * (i / FRAMES)) for i in range(FRAMES)])
    refine_e(frames)
    args.output.write_bytes(zlib.compress(frames.tobytes()))


if __name__ == "__main__":
    main()
