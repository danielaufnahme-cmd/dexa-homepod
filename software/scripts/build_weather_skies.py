#!/usr/bin/env python3
"""Build the sky backgrounds of the HomePod weather slide.

Everything is generated (fractal noise, gradients, glow), so there are no photo licences to track.
Writes to software/homepod/assets/weather/:

- 13 skies, 1280x720 JPEG: clear / partly / overcast / fog / rain / snow, each `_day` and `_night`, and `storm`
- `drift.png`   soft cloud wisps, tiles left-right (drifts across the cloudy scenes and the fog)
- `rain_far.png`, `rain_near.png`   motion-blurred rain streaks, tile in both directions
- `snow_far.png`, `snow_near.png`   soft snowflakes, tile in both directions

Same seed every run: the output only changes when this script changes. Files with the same name are
overwritten; nothing else is touched.

Usage: python3 software/scripts/build_weather_skies.py
"""

from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

OUT = Path(__file__).resolve().parents[1] / "homepod" / "assets" / "weather"
W, H = 1280, 720
SUN = (0.80, 0.21)  # centre of the sun / moon, as a fraction of the picture


def rgb(hexstr):
    h = hexstr.lstrip("#")
    return np.array([int(h[i : i + 2], 16) for i in (0, 2, 4)], dtype=np.float32) / 255.0


def smooth(a, lo, hi):
    t = np.clip((a - lo) / (hi - lo), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def fbm(w, h, cell, octaves, seed, stretch=1.0, gain=0.5):
    """Fractal value noise in 0..1. `cell` = size of the largest blobs in px, `stretch` > 1 = wider than tall."""
    rng = np.random.default_rng(seed)
    out = np.zeros((h, w), dtype=np.float32)
    amp, total = 1.0, 0.0
    for _ in range(octaves):
        gw = max(2, int(round(w / (cell * stretch))) + 2)
        gh = max(2, int(round(h / cell)) + 2)
        grid = (rng.random((gh, gw)) * 255).astype(np.uint8)
        layer = Image.fromarray(grid, "L").resize((w, h), Image.BICUBIC)
        out += amp * np.asarray(layer, dtype=np.float32) / 255.0
        total += amp
        amp *= gain
        cell = max(2.0, cell / 2.0)
    out /= total
    lo, hi = np.percentile(out, 1), np.percentile(out, 99)
    return np.clip((out - lo) / (hi - lo), 0.0, 1.0)


def gradient(stops):
    """Vertical gradient from [(pos 0..1, '#hex'), ...] as an (H, W, 3) float image."""
    ys = np.linspace(0.0, 1.0, H, dtype=np.float32)
    pos = [p for p, _ in stops]
    cols = np.stack([rgb(c) for _, c in stops])
    col = np.stack([np.interp(ys, pos, cols[:, i]) for i in range(3)], axis=1)
    return np.repeat(col[:, None, :], W, axis=1).astype(np.float32)


def radial(cx, cy):
    yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
    return np.hypot(xx - cx * W, yy - cy * H)


def mix(a, b, t):
    return a + (b - a) * (t[..., None] if t.ndim == 2 else t)


def save_jpg(img, name, grain=0.012, seed=99):
    rng = np.random.default_rng(seed)
    img = np.clip(img, 0.0, 1.0)
    calm = 1.0 - smooth(img.mean(axis=2), 0.85, 1.0)  # no grain in the blown-out sun
    img = img + (rng.normal(0.0, grain, img.shape[:2]).astype(np.float32) * calm)[..., None]  # hides gradient banding
    Image.fromarray((np.clip(img, 0, 1) * 255 + 0.5).astype(np.uint8), "RGB").save(OUT / name, quality=88, optimize=True)


def save_alpha(alpha, name, size=None):
    a = (np.clip(alpha, 0, 1) * 255 + 0.5).astype(np.uint8)
    rgba = np.dstack([np.full_like(a, 255)] * 3 + [a])
    im = Image.fromarray(rgba, "RGBA")
    if size:
        im = im.resize(size, Image.LANCZOS)
    im.save(OUT / name, optimize=True)


# ---------------------------------------------------------------------------------------------- pieces


def add_sun(img, strength=1.0, warm="#fff1cf"):
    """A sun as a camera sees it: a small blown-out disc inside a wide bloom, no drawn rays."""
    d = radial(*SUN)
    glow = 0.95 * np.exp(-((d / 34.0) ** 2)) + 0.50 * np.exp(-d / 85.0) + 0.26 * np.exp(-d / 280.0)
    # Screen blend: the bloom runs to white without the colour channels clipping one after another.
    light = np.clip((glow * strength)[..., None] * rgb(warm), 0.0, 1.0)
    img = 1.0 - (1.0 - np.clip(img, 0.0, 1.0)) * (1.0 - light)
    disc = smooth(-d, -30.0, -24.0) * min(1.0, strength + 0.1)
    return mix(img, np.ones(3, dtype=np.float32), np.clip(disc, 0, 1))


def add_stars(img, seed, density=1.0):
    rng = np.random.default_rng(seed)
    layer = np.zeros((H, W, 3), dtype=np.float32)
    n = int(1500 * density)
    xs, ys = rng.integers(0, W, n), (rng.random(n) ** 1.25 * H * 0.9).astype(int)
    mag = rng.random(n) ** 5.0  # most stars are faint, a few are bright
    tint = np.stack([1.0 - 0.2 * rng.random(n), 0.92 + 0.08 * rng.random(n), 0.85 + 0.15 * rng.random(n)], axis=1)
    layer[ys, xs] = (0.2 + 0.8 * mag)[:, None] * tint
    soft = np.asarray(Image.fromarray((layer * 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(1.1)), dtype=np.float32) / 255.0
    stars = layer * 0.85 + soft * 2.6
    fade = np.linspace(1.0, 0.25, H, dtype=np.float32)[:, None, None]  # haze near the horizon
    band = fbm(W, H, 260, 5, seed + 1, stretch=2.5)  # a faint milky band
    return img + stars * fade + (smooth(band, 0.55, 0.95) * 0.035)[..., None] * rgb("#aebbe0")


def add_moon(img, seed):
    d = radial(*SUN)
    r = 31.0
    img = img + (0.30 * np.exp(-d / 46.0) + 0.10 * np.exp(-d / 190.0))[..., None] * rgb("#c9d6f5")
    maria = fbm(W, H, 26, 4, seed)
    limb = np.sqrt(np.clip(1.0 - (d / r) ** 2, 0.0, 1.0))
    surface = (0.72 + 0.30 * limb) * (1.0 - 0.30 * smooth(maria, 0.45, 0.75))
    return mix(img, surface[..., None] * rgb("#f3f1e6"), smooth(-d, -r - 0.8, -r + 0.8))


def cumulus(img, seed, cover, lit, shade, mask_top=0.0, mask_bottom=0.62, edge=0.13):
    """Puffy clouds: density from noise, bright where the top faces the light, grey underneath."""
    d = fbm(W, H, 240, 6, seed, stretch=1.9, gain=0.52)
    d = 0.75 * d + 0.25 * fbm(W, H, 70, 4, seed + 7, stretch=1.4)
    ys = np.linspace(0.0, 1.0, H, dtype=np.float32)[:, None]
    band = smooth(ys, mask_top - 0.08, mask_top + 0.12) * (1.0 - smooth(ys, mask_bottom - 0.2, mask_bottom + 0.1))
    thr = 1.0 - cover
    alpha = smooth(d, thr, thr + edge) * band
    alpha = alpha * (1.0 - 0.9 * np.exp(-((radial(*SUN) / 115.0) ** 2)))  # the sun / moon stays in a gap
    below = np.roll(d, -14, axis=0)  # density a little further down: bigger = we are on a top edge
    top_light = np.clip(0.5 + 3.2 * (below - d), 0.0, 1.0)
    body = 1.0 - 0.55 * smooth(d, thr + edge, thr + edge + 0.35)  # thick parts are darker
    tone = np.clip(0.35 * top_light + 0.75 * body, 0.0, 1.0)
    col = mix(np.broadcast_to(rgb(shade), img.shape), np.broadcast_to(rgb(lit), img.shape), tone)
    return mix(img, col, np.clip(alpha, 0.0, 1.0) * 0.96)


def stratus(top, bottom, seed, contrast, cell=330, stretch=2.6, lit="#ffffff", rift=0.25):
    """A closed cloud deck seen from below: a grey gradient with large soft structure."""
    img = gradient([(0.0, top), (1.0, bottom)])
    big = fbm(W, H, cell, 6, seed, stretch=stretch, gain=0.55)
    fine = fbm(W, H, 90, 4, seed + 3, stretch=2.0)
    n = 0.72 * big + 0.28 * fine
    img = img * (1.0 + contrast * (n - 0.5) * 2.0)[..., None]
    rifts = smooth(n, 0.6, 1.0) * contrast * rift  # thinner places let a little light through
    return img + rifts[..., None] * rgb(lit)


def haze(img, color, amount, start=0.45):
    ys = np.linspace(0.0, 1.0, H, dtype=np.float32)[:, None]
    return mix(img, np.broadcast_to(rgb(color), img.shape), smooth(ys, start, 1.05) * amount * np.ones((1, W), dtype=np.float32))


def vignette(img, amount=0.16):
    yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
    r = np.hypot((xx - W / 2) / (W / 2), (yy - H / 2) / (H / 2))
    return img * (1.0 - amount * smooth(r, 0.6, 1.45))[..., None]


# ---------------------------------------------------------------------------------------------- skies


def day_sky():
    img = gradient([(0.0, "#1a5aa6"), (0.38, "#3f86cb"), (0.75, "#8dbce6"), (1.0, "#c3dcf0")])
    cirrus = fbm(W, H, 300, 5, 5, stretch=5.0)  # a few thin high wisps
    return img + (smooth(cirrus, 0.62, 0.98) * 0.09)[..., None]


def night_sky(seed=21, density=1.0):
    img = gradient([(0.0, "#03060f"), (0.5, "#081127"), (1.0, "#16233f")])
    return add_stars(img, seed, density)


def build_skies():
    save_jpg(vignette(add_sun(day_sky())), "clear_day.jpg")
    save_jpg(vignette(add_moon(night_sky(), 4), 0.22), "clear_night.jpg")

    img = cumulus(add_sun(day_sky(), 0.9), 31, cover=0.50, lit="#ffffff", shade="#8793a6")
    save_jpg(vignette(img), "partly_day.jpg")
    img = cumulus(add_moon(night_sky(22, 0.8), 4), 31, cover=0.50, lit="#4d5a78", shade="#0b1120")
    save_jpg(vignette(img, 0.22), "partly_night.jpg")

    img = stratus("#5d6772", "#a3abb1", 41, 0.20)
    d = radial(*SUN)  # the sun is only a brighter patch behind the deck
    img = img + (0.16 * np.exp(-d / 260.0))[..., None] * rgb("#fff6e0")
    save_jpg(vignette(img), "overcast_day.jpg")
    save_jpg(vignette(stratus("#0c1016", "#262d38", 41, 0.24, lit="#8fa0c0"), 0.2), "overcast_night.jpg")

    img = stratus("#8d9498", "#b9bdbd", 51, 0.05, cell=420, stretch=4.0)
    img = img + (0.13 * np.exp(-radial(*SUN) / 330.0))[..., None] * rgb("#fff3dc")
    save_jpg(haze(img, "#c6c8c5", 0.55, 0.25), "fog_day.jpg", grain=0.008)
    img = stratus("#15191d", "#34393d", 51, 0.06, cell=420, stretch=4.0, lit="#9aa3ad")
    save_jpg(haze(img, "#3b4044", 0.5, 0.25), "fog_night.jpg", grain=0.008)

    img = stratus("#2a323c", "#5c6670", 61, 0.26, cell=300, rift=0.1)
    save_jpg(vignette(haze(img, "#7d8890", 0.55), 0.2), "rain_day.jpg")
    img = stratus("#07090d", "#1b222b", 61, 0.30, cell=300, lit="#7f8ea8", rift=0.1)
    save_jpg(vignette(haze(img, "#2a323c", 0.5), 0.22), "rain_night.jpg")

    img = stratus("#7f8a96", "#c2c9cf", 71, 0.10, cell=380, stretch=3.2)
    save_jpg(haze(img, "#d6dbdf", 0.5, 0.3), "snow_day.jpg", grain=0.008)
    img = stratus("#161c26", "#39424f", 71, 0.14, cell=380, stretch=3.2, lit="#a9b6cc")
    save_jpg(vignette(haze(img, "#454e5a", 0.45, 0.3), 0.2), "snow_night.jpg")

    # Storm: a low, heavy cloud base with deep folds and a pale gap of light under it.
    img = stratus("#0a0d12", "#3a424c", 81, 0.42, cell=280, stretch=2.2, lit="#8f9bb0", rift=0.08)
    towers = fbm(W, H, 200, 6, 83, stretch=1.6)
    img = img * (0.62 + 0.55 * smooth(towers, 0.2, 0.85))[..., None]
    ys = np.linspace(0.0, 1.0, H, dtype=np.float32)[:, None]
    gap = (np.exp(-(((ys - 0.60) / 0.07) ** 2)) * 0.16) * np.ones((1, W), dtype=np.float32)
    save_jpg(vignette(img + gap[..., None] * rgb("#c9cfc0"), 0.3), "storm.jpg")


# ---------------------------------------------------------------------------------------------- moving layers


def build_drift():
    """Soft wisps that tile left-right: noise cross-faded with itself one tile further."""
    w, h = 1280, 440
    a = fbm(2 * w, h, 230, 6, 111, stretch=2.4, gain=0.55)
    u = np.linspace(0.0, 1.0, w, dtype=np.float32)[None, :]
    tile = a[:, w:] * (1.0 - u) + a[:, :w] * u
    ys = np.linspace(0.0, 1.0, h, dtype=np.float32)[:, None]
    alpha = smooth(tile, 0.42, 0.95) * smooth(ys, 0.0, 0.2) * (1.0 - smooth(ys, 0.7, 1.0))
    save_alpha(alpha * 0.9, "drift.png", (640, 220))


def streak_tile(name, n, length, width, alpha, slant, blur, seed, size=(640, 720)):
    """Rain as a long exposure would show it: thin streaks of different length, tiling in x and y."""
    w, h = size
    s = 2  # supersample
    im = Image.new("L", (w * s, h * s), 0)
    dr = ImageDraw.Draw(im)
    rng = np.random.default_rng(seed)
    for _ in range(n):
        x, y = rng.random() * w * s, rng.random() * h * s
        ln = rng.uniform(*length) * s
        a = int(255 * rng.uniform(*alpha))
        dx, dy = -slant * ln, ln
        for ox in (-w * s, 0, w * s):  # draw the copies that wrap around the edges
            for oy in (-h * s, 0, h * s):
                dr.line([(x + ox, y + oy), (x + ox + dx, y + oy + dy)], fill=a, width=max(1, int(round(rng.uniform(*width) * s))))
    im = im.filter(ImageFilter.GaussianBlur(blur * s)).resize((w, h), Image.LANCZOS)
    save_alpha(np.asarray(im, dtype=np.float32) / 255.0, name)


def flake_tile(name, n, radius, alpha, blur, seed, size=(640, 720)):
    w, h = size
    s = 2
    im = Image.new("L", (w * s, h * s), 0)
    dr = ImageDraw.Draw(im)
    rng = np.random.default_rng(seed)
    for _ in range(n):
        x, y = rng.random() * w * s, rng.random() * h * s
        r = rng.uniform(*radius) * s
        a = int(255 * rng.uniform(*alpha))
        for ox in (-w * s, 0, w * s):
            for oy in (-h * s, 0, h * s):
                dr.ellipse([x + ox - r, y + oy - r, x + ox + r, y + oy + r], fill=a)
    im = im.filter(ImageFilter.GaussianBlur(blur * s)).resize((w, h), Image.LANCZOS)
    save_alpha(np.asarray(im, dtype=np.float32) / 255.0, name)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    build_skies()
    build_drift()
    streak_tile("rain_far.png", 520, (16, 34), (0.5, 0.9), (0.10, 0.30), 0.16, 0.45, 201)
    streak_tile("rain_near.png", 130, (44, 96), (0.9, 1.5), (0.16, 0.42), 0.16, 0.7, 202)
    flake_tile("snow_far.png", 420, (0.8, 1.7), (0.35, 0.8), 0.5, 301)
    flake_tile("snow_near.png", 90, (2.0, 4.2), (0.4, 0.85), 1.3, 302)
    for f in sorted(OUT.iterdir()):
        print(f"{f.stat().st_size / 1024:7.0f} KB  {f.name}")


if __name__ == "__main__":
    main()
