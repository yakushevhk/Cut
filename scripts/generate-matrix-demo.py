#!/usr/bin/env python3
"""Generate the license-clean cyber demo footage used by examples/demo.

The clips are original procedural graphics inspired by phosphor-terminal
aesthetics — no frames, glyphs, or assets are copied from any film.
"""

from __future__ import annotations

import math
import random
import subprocess
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "examples" / "demo"
W, H, FPS, SECONDS = 1280, 720, 30, 4
FRAMES = FPS * SECONDS
FONT_PATH = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"
FONT = ImageFont.truetype(FONT_PATH, 18)
FONT_SMALL = ImageFont.truetype(FONT_PATH, 13)
GLYPHS = "01<>[]{}#$%&*+-=ΣΞΛΔΩ"


def ffmpeg_writer(path: Path):
    return subprocess.Popen(
        [
            "ffmpeg",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-s",
            f"{W}x{H}",
            "-r",
            str(FPS),
            "-i",
            "-",
            "-an",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-crf",
            "18",
            "-preset",
            "medium",
            str(path),
        ],
        stdin=subprocess.PIPE,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )


def finish_frame(img: Image.Image, frame: int, noise_amount: float = 4.0) -> np.ndarray:
    arr = np.asarray(img).astype(np.float32)
    # scanlines and a soft vignette keep the graphics dark rather than neon-flat
    scan = np.ones((H, 1), dtype=np.float32)
    scan[::2] = 0.88
    arr *= scan[:, :, None] if arr.ndim == 3 and arr.shape[2] == 3 else scan
    yy, xx = np.mgrid[0:H, 0:W]
    nx = (xx - W / 2) / (W / 2)
    ny = (yy - H / 2) / (H / 2)
    vignette = 1.0 - 0.36 * np.clip(nx * nx + ny * ny, 0, 1)
    arr *= vignette[:, :, None]
    rng = np.random.default_rng(10_000 + frame)
    arr += rng.normal(0, noise_amount, arr.shape)
    return np.clip(arr, 0, 255).astype(np.uint8)


def write_video(name: str, render_frame, poster_name: str):
    proc = ffmpeg_writer(OUT / name)
    poster = None
    assert proc.stdin is not None
    for frame in range(FRAMES):
        img = render_frame(frame / FPS, frame)
        arr = finish_frame(img, frame)
        if frame == 12:
            poster = Image.fromarray(arr)
        proc.stdin.write(arr.tobytes())
    proc.stdin.close()
    rc = proc.wait()
    if rc != 0:
        raise RuntimeError(f"ffmpeg failed for {name}")
    if poster:
        poster.save(OUT / poster_name, quality=90)


def digital_rain(t: float, frame: int) -> Image.Image:
    img = Image.new("RGB", (W, H), (0, 3, 1))
    draw = ImageDraw.Draw(img, "RGBA")
    rng = random.Random(4242)
    columns = []
    spacing = 24
    for x in range(8, W, spacing):
        columns.append(
            {
                "x": x,
                "speed": rng.uniform(105, 255),
                "offset": rng.uniform(0, H + 500),
                "trail": rng.randint(9, 19),
                "phase": rng.random() * 20,
            }
        )
    for col in columns:
        head = (col["offset"] + col["speed"] * t) % (H + 360) - 220
        # occasional glitch-bright column pulses
        pulse = 1.0 + 0.7 * max(0.0, math.sin(t * 3.7 + col["phase"]))
        for n in range(col["trail"]):
            y = head - n * 23
            if y < -24 or y > H + 24:
                continue
            fade = (1 - n / col["trail"]) ** 1.8
            green = int(72 + 168 * fade * pulse)
            alpha = int(34 + 210 * fade)
            row = int((y + col["offset"]) / 23)
            glyph = GLYPHS[(row * 17 + col["x"] * 5 + int(t * (2 if n == 0 else 0))) % len(GLYPHS)]
            color = (30, min(255, green), 88, alpha)
            if n == 0:
                color = (178, 255, 205, 235)
            draw.text((col["x"], y), glyph, font=FONT, fill=color)
    # subtle horizontal data bands
    for band in range(5):
        y = int((band * 173 + t * 34) % H)
        draw.rectangle((0, y, W, y + 1), fill=(20, 120, 55, 28))
    return img.filter(ImageFilter.GaussianBlur(0.15))


def neon_grid(t: float, frame: int) -> Image.Image:
    img = Image.new("RGB", (W, H), (0, 2, 2))
    draw = ImageDraw.Draw(img, "RGBA")
    horizon = 250
    cx = W / 2
    # distant skyline slabs
    for i in range(42):
        seed = random.Random(900 + i)
        x0 = i * 34 - 40
        bw = seed.randint(18, 42)
        bh = seed.randint(45, 150)
        glow = seed.randint(18, 55)
        draw.rectangle((x0, horizon - bh, x0 + bw, horizon), fill=(0, glow, 30, 95), outline=(25, 130, 70, 80))
    # perspective floor grid: z positions move toward the viewer
    speed = 0.62
    for k in range(28):
        z = ((k / 28 + t * speed / 4) % 1.0) ** 2
        y = horizon + z * (H - horizon + 120)
        if y >= H:
            continue
        alpha = int(20 + 155 * z)
        width = max(1, int(1 + z * 2))
        draw.line((0, y, W, y), fill=(20, 210, 90, alpha), width=width)
    for lane in range(-15, 16):
        bottom_x = cx + lane * 135
        draw.line((cx + lane * 10, horizon, bottom_x, H + 40), fill=(20, 170, 76, 78), width=1)
    # moving circuit packets
    for i in range(18):
        seed = random.Random(1300 + i)
        lane = seed.randint(-11, 11)
        z = (seed.random() + t * (0.22 + seed.random() * 0.32)) % 1.0
        y = horizon + (z**1.7) * (H - horizon)
        x = cx + lane * (11 + z * 118)
        size = 2 + z * 8
        alpha = int(45 + z * 190)
        draw.rounded_rectangle(
            (x - size, y - size * 0.45, x + size, y + size * 0.45),
            radius=size * 0.4,
            fill=(72, 235, 130, alpha),
        )
    # sparse overhead star/data points
    for i in range(80):
        seed = random.Random(3000 + i)
        x = seed.uniform(0, W)
        y = seed.uniform(0, horizon - 12)
        twinkle = 0.45 + 0.55 * math.sin(t * 2 + seed.random() * 6)
        draw.point((x, y), fill=(70, 220, 130, int(80 + 110 * twinkle)))
    return img.filter(ImageFilter.GaussianBlur(0.2))


def data_tunnel(t: float, frame: int) -> Image.Image:
    img = Image.new("RGB", (W, H), (0, 2, 1))
    draw = ImageDraw.Draw(img, "RGBA")
    cx, cy = W / 2, H / 2
    # nested rotating rings flying outward
    for i in range(24):
        z = ((i / 24) + t * 0.34) % 1.0
        scale = z**1.8
        rw = 30 + scale * 760
        rh = 20 + scale * 430
        alpha = int(24 + 190 * z)
        width = max(1, int(1 + z * 4))
        angle = t * 0.24 + i * 0.22
        # approximated rotated rounded rectangles as polygons
        pts = []
        sides = 8
        for s in range(sides):
            theta = angle + s * math.tau / sides
            x = math.cos(theta) * rw / 2
            y = math.sin(theta) * rh / 2
            pts.append((cx + x, cy + y))
        draw.polygon(pts, outline=(28, 225, 104, alpha))
        if i % 4 == 0:
            draw.line((cx, cy, pts[0][0], pts[0][1]), fill=(40, 235, 120, max(20, alpha // 3)), width=width)
    # radial packet ticks
    for i in range(36):
        theta = i * math.tau / 36 + t * 0.48
        z = (0.18 + ((i * 0.073 + t * 0.25) % 1.0)) % 1.0
        r = 55 + z * 520
        x = cx + math.cos(theta) * r * 1.25
        y = cy + math.sin(theta) * r * 0.72
        length = 5 + z * 18
        x2 = cx + math.cos(theta) * (r + length) * 1.25
        y2 = cy + math.sin(theta) * (r + length) * 0.72
        draw.line((x, y, x2, y2), fill=(120, 255, 165, int(40 + z * 170)), width=max(1, int(z * 4)))
    # central aperture
    draw.ellipse((cx - 42, cy - 28, cx + 42, cy + 28), outline=(150, 255, 190, 190), width=2)
    draw.ellipse((cx - 18, cy - 11, cx + 18, cy + 11), fill=(85, 240, 140, 70))
    return img.filter(ImageFilter.GaussianBlur(0.2))


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    write_video("digital-rain.mp4", digital_rain, "digital-rain.jpg")
    write_video("neon-grid.mp4", neon_grid, "neon-grid.jpg")
    write_video("data-tunnel.mp4", data_tunnel, "data-tunnel.jpg")
    print("generated cyber demo clips in examples/demo")


if __name__ == "__main__":
    main()
