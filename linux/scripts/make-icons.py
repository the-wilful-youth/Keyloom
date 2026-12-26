#!/usr/bin/env python3
"""Regenerates the hicolor PNG icons in packaging/icons from the Mac icon (macos/Resources/AppIcon.icns, drawn by
macos/Scripts/make-icon.swift). Needs Pillow. The output is committed; run this only when the Mac icon changes.
    python3 scripts/make-icons.py
Exact-size renders are used where the icns has them; 16/24/48 px are downscaled from the next render up that has the
same level of detail (the Mac renderer drops the text lines at 32 px and below)."""
import pathlib
from PIL import Image

LINUX = pathlib.Path(__file__).resolve().parent.parent
ICNS = LINUX.parent / "macos" / "Resources" / "AppIcon.icns"
OUT = LINUX / "packaging" / "icons" / "hicolor"
APP_ID = "io.github.the_wilful_youth.Keyloom"
# hicolor size -> (icns base size, scale) of the render it comes from
SOURCES = {16: (16, 2), 24: (16, 2), 32: (16, 2), 48: (32, 2), 64: (32, 2), 128: (128, 1), 256: (256, 1), 512: (512, 1)}


def render(base: int, scale: int) -> Image.Image:
    im = Image.open(ICNS)
    im.size = (base, base)  # selects the representation; load(scale) picks @1x/@2x
    im.load(scale=scale)
    return im.convert("RGBA")


for size, (base, scale) in SOURCES.items():
    im = render(base, scale)
    if im.width != size:
        im = im.resize((size, size), Image.Resampling.LANCZOS)
    dest = OUT / f"{size}x{size}" / "apps" / f"{APP_ID}.png"
    dest.parent.mkdir(parents=True, exist_ok=True)
    im.save(dest, optimize=True)
    assert Image.open(dest).size == (size, size), dest  # self-check
    print(dest.relative_to(LINUX))
