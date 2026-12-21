#!/usr/bin/env python3
"""Procedurally render the bundled sticker shapes with PIL — license-free,
self-contained like the sounds library. Re-run to regenerate assets/stickers/."""
import math
import os
import sys

USAGE = "usage: generate-stickers.py"
if "--help" in sys.argv[1:]:
    print(USAGE)
    raise SystemExit(0)
if len(sys.argv) != 1:
    print(USAGE, file=sys.stderr)
    raise SystemExit(2)

from PIL import Image, ImageDraw

SIZE = 256
OUT = os.path.join(os.path.dirname(__file__), "..", "assets", "stickers")
os.makedirs(OUT, exist_ok=True)

YELLOW = (255, 200, 40, 255)
RED = (235, 60, 75, 255)
BLUE = (70, 130, 240, 255)
GREEN = (60, 190, 110, 255)
ORANGE = (250, 140, 40, 255)
PURPLE = (150, 90, 230, 255)


def canvas():
    return Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))


def save(img, name):
    img.save(os.path.join(OUT, f"{name}.png"))


def star_points(cx, cy, outer, inner, points=5, rotation=-90):
    pts = []
    for i in range(points * 2):
        radius = outer if i % 2 == 0 else inner
        angle = math.radians(rotation + i * 180 / points)
        pts.append((cx + radius * math.cos(angle), cy + radius * math.sin(angle)))
    return pts


# star
img = canvas()
d = ImageDraw.Draw(img)
d.polygon(star_points(128, 128, 110, 45), fill=YELLOW)
save(img, "star")

# heart — two circles + rotated square
img = canvas()
d = ImageDraw.Draw(img)
d.ellipse((48, 40, 138, 130), fill=RED)
d.ellipse((118, 40, 208, 130), fill=RED)
d.polygon([(128, 220), (53, 105), (203, 105)], fill=RED)
save(img, "heart")

# arrow right
img = canvas()
d = ImageDraw.Draw(img)
d.polygon([(30, 100), (150, 100), (150, 60), (230, 128), (150, 196), (150, 156), (30, 156)], fill=BLUE)
save(img, "arrow")

# circle ring
img = canvas()
d = ImageDraw.Draw(img)
d.ellipse((38, 38, 218, 218), fill=GREEN)
d.ellipse((78, 78, 178, 178), fill=(0, 0, 0, 0))
save(img, "ring")

# triangle warning-ish
img = canvas()
d = ImageDraw.Draw(img)
d.polygon([(128, 36), (232, 216), (24, 216)], fill=ORANGE)
save(img, "triangle")

# burst / bang shape (12-point star)
img = canvas()
d = ImageDraw.Draw(img)
d.polygon(star_points(128, 128, 115, 75, points=12), fill=PURPLE)
save(img, "burst")

# checkmark circle
img = canvas()
d = ImageDraw.Draw(img)
d.ellipse((36, 36, 220, 220), fill=GREEN)
d.line([(75, 130), (115, 170), (185, 90)], fill=(255, 255, 255, 255), width=26, joint="curve")
save(img, "check")

# cross/x mark
img = canvas()
d = ImageDraw.Draw(img)
d.ellipse((36, 36, 220, 220), fill=RED)
d.line([(85, 85), (171, 171)], fill=(255, 255, 255, 255), width=26)
d.line([(171, 85), (85, 171)], fill=(255, 255, 255, 255), width=26)
save(img, "cross")

print("generated:", len(os.listdir(OUT)), "stickers")
