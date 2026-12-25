"""Draws the website's hero background: the Earth's horizon in pixels, by day and by night.

    pip install numpy pillow
    python3 frontend/scripts/art/horizon.py frontend/public/art

The same seed gives the same picture. The site shows it enlarged with `image-rendering: pixelated`.
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

W, H = 720, 270
RADIUS = 620.0
TOP = 78  # the highest point of the horizon, in pixels from the top
CX, CY = W / 2, TOP + RADIUS

BAYER = np.array([[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]]) / 16 + 1 / 32
yy, xx = np.mgrid[0:H, 0:W]
dither = np.tile(BAYER, (H // 4 + 1, W // 4 + 1))[:H, :W]


def hexes(*colours):
    return np.array([[int(c[i:i + 2], 16) for i in (1, 3, 5)] for c in colours], dtype=np.uint8)


def noise(points, seed):
    """Smooth value noise at 3D points, 0 to 1."""
    rng = np.random.default_rng(seed)
    table = rng.random((64, 64, 64))
    cell = np.floor(points).astype(int)
    part = points - cell
    part = part * part * (3 - 2 * part)
    total = 0
    for dx in (0, 1):
        for dy in (0, 1):
            for dz in (0, 1):
                weight = np.ones(points.shape[:-1])
                for axis, d in enumerate((dx, dy, dz)):
                    weight = weight * (part[..., axis] if d else 1 - part[..., axis])
                total = total + weight * table[(cell[..., 0] + dx) % 64, (cell[..., 1] + dy) % 64, (cell[..., 2] + dz) % 64]
    return total


def fbm(points, seed, octaves=5):
    value, size, total = 0, 1.0, 0
    for octave in range(octaves):
        value = value + size * noise(points * 2 ** octave, seed + octave)
        total += size
        size *= 0.55
    return value / total


# Every pixel inside the disc is a point on the globe, seen from above and tilted towards us.
dx, dy = (xx - CX) / RADIUS, (yy - CY) / RADIUS
inside = dx ** 2 + dy ** 2 < 1
dz = np.sqrt(np.clip(1 - dx ** 2 - dy ** 2, 0, 1))
tilt = 0.86
gx, gy, gz = dx, dy * np.cos(tilt) - dz * np.sin(tilt), dy * np.sin(tilt) + dz * np.cos(tilt)
globe = np.stack([gx, gy, gz], axis=-1)
depth = np.clip((yy - (CY - np.sqrt(np.clip(RADIUS ** 2 - (xx - CX) ** 2, 0, None)))) / (H - TOP), 0, 1)

land = fbm(globe * 4.2 + 11.3, 5, 6)
is_land = land > 0.515
height = np.clip((land - 0.515) * 9, 0, 1)
cloud = fbm(globe * np.array([5.5, 13, 9]) + 40, 41, 5)
lat = np.degrees(np.arcsin(np.clip(gy, -1, 1)))
lon = np.degrees(np.arctan2(gx, gz))
grid = (np.abs((lat + 90) % 10 - 5) > 4.86) | (np.abs((lon + 180) % 10 - 5) > 4.86)


def pick(value, colours):
    """Shades from a palette, with ordered dithering between neighbours."""
    step = np.clip(value, 0, 0.9999) * (len(colours) - 1)
    index = np.floor(step).astype(int)
    index = index + ((step - index) > dither)
    return colours[np.clip(index, 0, len(colours) - 1)]


def paint(night):
    image = np.zeros((H, W, 4), dtype=np.uint8)
    above = ~inside
    distance = np.clip((np.sqrt((xx - CX) ** 2 + (yy - CY) ** 2) - RADIUS) / 78, 0, 1)

    # The air: a band of light on the horizon which thins out into the page, pixel by pixel.
    if night:
        air = hexes('#4c86ff', '#2a56c9', '#173689', '#0e2154')
        glow = (1 - distance) ** 2.6
    else:
        air = hexes('#8fbcff', '#a9ccff', '#c5deff', '#dcebff')
        glow = (1 - distance) ** 1.5
    colour = pick(distance * 1.05, air)
    shown = above & (glow > dither * 0.98 + 0.02)
    image[shown, :3], image[shown, 3] = colour[shown], 255

    # Water and land.
    if night:
        water = hexes('#2c5cd6', '#16357f', '#0f2459', '#0b1a42', '#091536')
        ground = hexes('#2f63dc', '#1d418f', '#152f6b', '#102654')
    else:
        water = hexes('#cfe4ff', '#8ebcff', '#5f9bfb', '#3f7df3', '#2f68e6')
        ground = hexes('#a8ccff', '#4d84ea', '#2f62cf', '#234fb2', '#1b3f94')
    rim = np.clip(depth * 5.2, 0, 1) * 0.55 + depth * 0.45
    ripple = (fbm(globe * np.array([16, 60, 40]), 77, 3) - 0.5) * 0.5
    sea = pick(np.clip(rim + ripple * (0.4 if night else 0.7), 0, 1), water)
    soil = pick(np.clip(rim * 0.72 + height * 0.42 + ripple * 0.3, 0, 1), ground)
    body = np.where(is_land[..., None], soil, sea)
    image[inside, :3], image[inside, 3] = body[inside], 255

    # Lines of latitude and longitude, faint and dotted.
    lines = inside & grid & ((xx + 2 * yy) % 5 < 2) & (depth > 0.05)
    tint = np.array([110, 160, 255] if night else [214, 232, 255])
    mix = 0.30 if night else 0.55
    image[lines, :3] = (image[lines, :3] * (1 - mix) + tint * mix).astype(np.uint8)

    # City lights, close together near the coasts.
    if night:
        rng = np.random.default_rng(9)
        crowd = np.clip((fbm(globe * 20 + 5, 123, 4) - 0.50) * 7, 0, 1) * np.clip(1.25 - height, 0.25, 1)
        lit = inside & is_land & (rng.random((H, W)) < crowd * 0.32) & (depth > 0.03)
        lamp = hexes('#ffe9b0', '#ffd27a', '#f7a94b')
        image[lit, :3] = lamp[rng.integers(0, 3, lit.sum())]

    # Clouds, with a shadow a pixel below.
    thick = np.clip((cloud - (0.60 if night else 0.555)) * 9, 0, 1) * np.clip(depth * 9, 0.25, 1)
    white = hexes('#23407f', '#2f55a6') if night else hexes('#ffffff', '#eaf3ff')
    shade = inside & (np.roll(np.roll(thick, 3, axis=0), 2, axis=1) > dither) & (thick <= dither)
    image[shade, :3] = (image[shade, :3] * (0.8 if night else 0.86)).astype(np.uint8)
    cover = inside & (thick > dither)
    image[cover, :3] = white[(np.roll(thick, -2, axis=0) < thick * 0.86).astype(int)][cover]

    if night:
        rng = np.random.default_rng(3)
        for _ in range(110):
            x, y = int(rng.integers(0, W)), int(rng.integers(0, H - 60))
            if above[y, x] and not shown[y, x]:
                image[y, x] = (*[(200, 215, 255), (120, 150, 220), (90, 115, 180)][int(rng.integers(0, 3))], 255)
    return image


def main():
    out = Path(sys.argv[1] if len(sys.argv) > 1 else '.')
    for name, night in (('horizon-day', False), ('horizon-night', True)):
        Image.fromarray(paint(night), 'RGBA').save(out / f'{name}-v1.webp', lossless=True, quality=100, method=6)
        print(name, (out / f'{name}-v1.webp').stat().st_size, 'bytes')


main()
