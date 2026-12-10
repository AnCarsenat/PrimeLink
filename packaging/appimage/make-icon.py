#!/usr/bin/env python3
"""Render packaging/appimage/primelink.png (256x256): a generic stylised calculator, the same
design as the window icon drawn in crates/primelink-gui (app_icon), at higher resolution.

Needs Pillow. The PNG is committed, so this only has to be rerun when the design changes:
    python3 packaging/appimage/make-icon.py
"""
import math
from pathlib import Path

from PIL import Image, ImageDraw

SIZE = 256
SS = 4  # supersampling for smooth edges
S = SIZE * SS / 64  # the design is laid out on a 64x64 grid


def box(x0, y0, x1, y1):
    return [x0 * S, y0 * S, x1 * S, y1 * S]


img = Image.new("RGBA", (SIZE * SS, SIZE * SS), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
d.rounded_rectangle(box(12, 4, 52, 62), radius=7 * S, fill=(38, 40, 46, 255))  # body
d.rounded_rectangle(box(20, 8, 44, 14), radius=1 * S, fill=(70, 74, 84, 255))  # top strip
d.rounded_rectangle(box(18, 20, 46, 39), radius=2 * S, fill=(90, 170, 255, 255))  # screen
# a little plot on the screen
pts = [(20 + i * 0.5, 32 - 6 * math.sin(i / 6)) for i in range(0, 49)]
d.line([(x * S, y * S) for x, y in pts], fill=(235, 245, 255, 255), width=int(1.2 * S))
for row in range(3):  # keys
    for col in range(4):
        x0, y0 = 18 + col * 7.5, 44 + row * 5.5
        d.rounded_rectangle(box(x0, y0, x0 + 5.5, y0 + 3.5), radius=0.8 * S,
                            fill=(200, 200, 205, 255) if (row, col) != (2, 3) else (90, 170, 255, 255))

out = Path(__file__).with_name("primelink.png")
img.resize((SIZE, SIZE), Image.LANCZOS).save(out, optimize=True)
print(out)
