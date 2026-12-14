#!/usr/bin/env python3
"""Regenerate the raster app icons from packaging/freebv.svg.

Writes packaging/freebv.png (window icon, AppImage, Linux 256x256),
packaging/windows/freebv.ico (exe and installer) and
packaging/macos/freebv.icns (app bundle). Each size is rendered from the
SVG on its own, so small sizes stay sharp.

Needs: pip install cairosvg pillow   (run from the repository root)
"""
import io

import cairosvg
from PIL import Image

SVG = "packaging/freebv.svg"


def render(size):
    png = cairosvg.svg2png(url=SVG, output_width=size, output_height=size)
    return Image.open(io.BytesIO(png)).convert("RGBA")


def save_set(path, fmt, sizes):
    imgs = [render(n) for n in sizes]
    extra = {"sizes": [i.size for i in imgs]} if fmt == "ICO" else {}
    imgs[0].save(path, format=fmt, append_images=imgs[1:], **extra)


render(256).save("packaging/freebv.png")
save_set("packaging/windows/freebv.ico", "ICO", (256, 128, 64, 48, 32, 24, 16))
save_set("packaging/macos/freebv.icns", "ICNS", (1024, 512, 256, 128, 64, 32, 16))
