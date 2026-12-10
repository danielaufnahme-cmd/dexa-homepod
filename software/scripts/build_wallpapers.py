#!/usr/bin/env python3
"""Build Homepot wallpaper presets from ~/Pictures/wallpapers.

- Skips the `.originals` folder.
- Removes duplicates: same file name with another extension AND visually identical
  images with different names (perceptual dHash, small Hamming distance).
- Keeps the highest-resolution copy of each image.
- Writes 1280x720 JPEGs (7" Touch Display 2, cover-cropped) + 240x144 thumbnails to
  software/homepot/assets/wallpapers/ (and thumbs/), and the built-in default
  software/homepot/assets/wallpaper.jpg from DEFAULT_WALLPAPER.
- Never deletes: files with the same name are overwritten, other old files stay and are listed.
  The source images are only read.

Usage: python3 software/scripts/build_wallpapers.py [SRC_DIR]
"""

import os
import sys
from pathlib import Path

from PIL import Image, ImageOps

SRC = Path(sys.argv[1] if len(sys.argv) > 1 else "~/Pictures/wallpapers").expanduser()
OUT = Path(__file__).resolve().parents[1] / "homepot" / "assets" / "wallpapers"
THUMBS = OUT / "thumbs"
SCREEN = (1280, 720)
DEFAULT_WALLPAPER = "dark-pine-forest-cabin-photo"
DEFAULT_OUT = OUT.parent / "wallpaper.jpg"
THUMB = (240, 144)
EXTS = {".png", ".jpg", ".jpeg", ".webp"}
HASH_DIST = 10  # out of 256 bits


def dhash(img: Image.Image, size: int = 16) -> int:
    g = img.convert("L").resize((size + 1, size), Image.LANCZOS)
    px = list(g.getdata())
    bits = 0
    for y in range(size):
        for x in range(size):
            left = px[y * (size + 1) + x]
            right = px[y * (size + 1) + x + 1]
            bits = (bits << 1) | (1 if left > right else 0)
    return bits


def main() -> None:
    files = sorted(p for p in SRC.iterdir() if p.is_file() and p.suffix.lower() in EXTS)
    entries = []
    for p in files:
        try:
            with Image.open(p) as im:
                im.load()
                entries.append({
                    "path": p,
                    "stem": p.stem,
                    "pixels": im.width * im.height,
                    "hash": dhash(im),
                })
        except Exception as e:  # noqa: BLE001
            print(f"skip {p.name}: {e}")

    # Group duplicates (same stem OR visually identical).
    groups: list[list[dict]] = []
    for e in entries:
        for g in groups:
            if any(e["stem"] == o["stem"] or bin(e["hash"] ^ o["hash"]).count("1") <= HASH_DIST for o in g):
                g.append(e)
                break
        else:
            groups.append([e])

    OUT.mkdir(parents=True, exist_ok=True)
    THUMBS.mkdir(parents=True, exist_ok=True)

    kept = []
    for g in groups:
        best = max(g, key=lambda e: e["pixels"])
        name = best["stem"]
        with Image.open(best["path"]) as im:
            im = im.convert("RGB")
            ImageOps.fit(im, SCREEN, Image.LANCZOS).save(OUT / f"{name}.jpg", quality=88, optimize=True)
            ImageOps.fit(im, THUMB, Image.LANCZOS).save(THUMBS / f"{name}.jpg", quality=80, optimize=True)
            if name == DEFAULT_WALLPAPER:
                ImageOps.fit(im, SCREEN, Image.LANCZOS).save(DEFAULT_OUT, quality=85, optimize=True)
        dropped = [e["path"].name for e in g if e is not best]
        kept.append(name)
        note = f"  (dropped duplicates: {', '.join(dropped)})" if dropped else ""
        print(f"keep {best['path'].name}{note}")

    stale = sorted(p.name for p in OUT.glob("*.jpg") if p.stem not in kept)
    if stale:
        print("not rebuilt (left in place): " + ", ".join(stale))
    print(f"\n{len(entries)} files -> {len(kept)} unique wallpapers in {OUT}")


if __name__ == "__main__":
    main()
