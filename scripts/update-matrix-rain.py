#!/usr/bin/env python3
"""Download and convert the public-domain Matrix digital-rain demo asset.

Source: https://commons.wikimedia.org/wiki/File:The_Matrix_film_logo_over_animated_digital_rain.gif
The source is an unofficial public-domain composition; the Matrix wordmark is
trademarked and must retain attribution/provenance in examples/demo/CREDITS.md.
"""

from __future__ import annotations

import hashlib
import subprocess
import tempfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "examples" / "demo"
URL = "https://upload.wikimedia.org/wikipedia/commons/0/0d/The_Matrix_film_logo_over_animated_digital_rain.gif"
SHA256 = "26caa6e57b1ca947937f93080b1138d4d6dd8b5d35e7f396ab1f27205cf3b5c6"
USER_AGENT = "CutEditorDemo/1.0"


def download() -> bytes:
    request = urllib.request.Request(URL, headers={"User-Agent": USER_AGENT})
    with urllib.request.urlopen(request, timeout=30) as response:
        data = response.read()
    digest = hashlib.sha256(data).hexdigest()
    if digest != SHA256:
        raise RuntimeError(f"unexpected Matrix rain source sha256: {digest}")
    return data


def run(command: list[str]) -> None:
    subprocess.run(command, check=True)


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    data = download()
    with tempfile.TemporaryDirectory() as tmp:
        source = Path(tmp) / "matrix-rain.gif"
        source.write_bytes(data)
        video = OUT / "matrix-rain.mp4"
        # The source is a 500x400 seamless loop. A center 16:9 crop keeps the
        # film-style wordmark and rain dense after scaling to the demo canvas.
        vf = (
            "crop=500:281:0:60,"
            "scale=1280:720:flags=lanczos,"
            "unsharp=5:5:0.35:5:5:0.0,"
            "fps=30,format=yuv420p"
        )
        run([
            "ffmpeg", "-y", "-v", "error", "-i", str(source), "-t", "4",
            "-vf", vf, "-c:v", "libx264", "-preset", "medium", "-crf", "18",
            "-an", str(video),
        ])
    print("updated examples/demo/matrix-rain.mp4")


if __name__ == "__main__":
    main()
