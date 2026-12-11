"""Cut the pinball parts out of assets/components.png.

The sheet has a painted, blurry background instead of transparency. Each part
has a crisp dark outline, so the background is whatever can be reached from
the edge of the part's box without crossing a sharp edge.

Run from the project folder:  python tools/cut_pinball_art.py
"""
import sys
import numpy as np
from PIL import Image, ImageFilter
from scipy import ndimage

SHEET = "assets/components.png"
TABLE = "assets/interface.png"
OUT = "assets/pinball/"

# name: (left, top, right, bottom) on the sheet, generous.
PARTS = {
    "bumper": (30, 15, 245, 240),
    "bumper_small": (458, 35, 615, 240),
    "hole": (632, 45, 862, 232),
    "target": (868, 30, 962, 215),
    "sling_left": (505, 245, 618, 465),
    "sling_right": (622, 245, 735, 465),
    "flipper": (28, 468, 242, 618),
    "ball": (1335, 450, 1505, 615),
    "station": (10, 610, 480, 965),
    "lamp_on": (1180, 285, 1240, 340),
    "lamp_off": (1180, 357, 1240, 412),
}

def cut(sheet, box):
    part = sheet.crop(box)
    rgb = np.asarray(part.convert("RGB")).astype(np.float32)
    grey = rgb.mean(axis=2)
    edges = np.hypot(ndimage.sobel(grey, axis=0), ndimage.sobel(grey, axis=1))
    dark = grey < 34
    # Sharp edges and the dark outline stop the flood.
    wall = ndimage.binary_dilation((edges > 110) | dark, iterations=1)
    open_area, _ = ndimage.label(~wall)
    border = np.zeros_like(wall)
    border[0, :] = border[-1, :] = border[:, 0] = border[:, -1] = True
    outside_labels = np.unique(open_area[border & ~wall])
    outside = np.isin(open_area, outside_labels[outside_labels > 0])
    outside = ndimage.binary_dilation(outside, iterations=2)
    solid = ndimage.binary_fill_holes(~outside)
    # Keep the biggest piece: neighbours may poke into the box.
    pieces, count = ndimage.label(solid)
    if count > 1:
        sizes = ndimage.sum(solid, pieces, range(1, count + 1))
        solid = pieces == (1 + int(np.argmax(sizes)))
    # Thin leftovers of shadow hang on by a thread: opening removes them.
    solid = ndimage.binary_opening(solid, iterations=3)
    pieces, count = ndimage.label(solid)
    if count > 1:
        sizes = ndimage.sum(solid, pieces, range(1, count + 1))
        solid = pieces == (1 + int(np.argmax(sizes)))
    alpha = Image.fromarray((solid * 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(0.8))
    out = part.convert("RGBA")
    out.putalpha(alpha)
    return out.crop(out.getbbox())

def main():
    sheet = Image.open(SHEET)
    for name, box in PARTS.items():
        part = cut(sheet, box)
        part.save(OUT + name + ".png", optimize=True)
        print(name, part.size)
    # The table itself is a photo-like picture: JPEG keeps the program small.
    Image.open(TABLE).convert("RGB").save(OUT + "table.jpg", quality=88)

if __name__ == "__main__":
    sys.exit(main())
