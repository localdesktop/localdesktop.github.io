#!/usr/bin/env python3
"""Split a full-bleed AndroLomiri icon into the layers of an Android adaptive icon.

    scripts/make-icons.py <source.png> <output dir>

The source is the finished icon: a white disc with coloured crescents on a flat coloured square.
Writes `icon.png` (the disc and crescents on transparency, sized to fit Android's safe zone, so no
launcher mask clips it) and `icon-monochrome.png` (just the crescents, which the system tints for
themed icons). Prints the background colour as `#RRGGBB`, for the manifest's `icon_background`.
"""

import sys
from pathlib import Path

import numpy as np
from PIL import Image

CANVAS = 1024
# Adaptive icons are 108dp, and anything outside the middle 66dp may be masked away.
SAFE = round(CANVAS * 66 / 108)


def distance(pixels, colour):
    return np.sqrt(((pixels - np.asarray(colour, dtype=float)) ** 2).sum(axis=2))


def split(source):
    """(foreground, monochrome, background colour), the first two as RGBA images."""
    rgb = np.asarray(Image.open(source).convert("RGB"), dtype=float)
    background = rgb[2, 2]
    white = np.array([255.0, 255.0, 255.0])

    # How much of each pixel is "not background": 0 on the square, 1 on the disc and crescents,
    # and the antialiased fraction along the disc's rim. Measured as distance from the background
    # colour, which is only right where the pixel is a mix of white and background, so the interior
    # (where a blue crescent's edge can be nearer the green than white is) is forced to opaque.
    coverage = np.clip(distance(rgb, background) / np.linalg.norm(white - background), 0.0, 1.0)
    ys, xs = np.where(coverage > 0.5)
    left, top, right, bottom = xs.min(), ys.min(), xs.max() + 1, ys.max() + 1
    centre_x, centre_y = (left + right) / 2, (top + bottom) / 2
    radius = (right - left) / 2
    columns, rows = np.meshgrid(np.arange(rgb.shape[1]) - centre_x, np.arange(rgb.shape[0]) - centre_y)
    from_centre = np.hypot(columns, rows)
    rim = 3.0
    coverage[from_centre < radius - rim] = 1.0
    coverage[from_centre > radius + rim] = 0.0
    safe = np.maximum(coverage, 1e-6)[..., None]
    colour = np.clip((rgb - (1.0 - coverage[..., None]) * background) / safe, 0, 255)
    foreground = np.dstack([colour, coverage * 255.0]).astype(np.uint8)

    # The crescents: whatever inside the disc is not white. The reference is the most saturated
    # pixel, so the antialiased edges scale between white and that colour.
    inside = from_centre < radius - 4
    from_white = distance(rgb, white) * inside
    strongest = from_white.max()
    crescents = np.clip(from_white / strongest, 0.0, 1.0)
    mono = np.zeros(rgb.shape[:2] + (4,), dtype=np.uint8)
    mono[..., 3] = (crescents * 255).astype(np.uint8)

    def place(layer):
        cropped = Image.fromarray(layer, "RGBA").crop((left, top, right, bottom))
        # Premultiplied, so the transparent edge does not bleed its colour into the result.
        resized = cropped.convert("RGBa").resize((SAFE, SAFE), Image.LANCZOS).convert("RGBA")
        canvas = Image.new("RGBA", (CANVAS, CANVAS), (0, 0, 0, 0))
        canvas.alpha_composite(resized, ((CANVAS - SAFE) // 2, (CANVAS - SAFE) // 2))
        return canvas

    return place(foreground), place(mono), "#%02X%02X%02X" % tuple(int(c) for c in background)


def main(argv):
    if len(argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    source, output = Path(argv[1]), Path(argv[2])
    foreground, monochrome, background = split(source)
    output.mkdir(parents=True, exist_ok=True)
    foreground.save(output / "icon.png", optimize=True)
    monochrome.save(output / "icon-monochrome.png", optimize=True)
    print(background)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
