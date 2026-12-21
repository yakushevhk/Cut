#!/usr/bin/env python3
"""Refresh the Matrix film-trailer excerpt used by examples/demo.

The source is the 1999 theatrical trailer copy archived at archive.org. The
script downloads that exact source, verifies its SHA-256, then cuts a 12
second montage of recognisable frames — dojo fight, subway hit, helicopter
jump, rooftop bullet time, Neo, Morpheus, and the closing title — while
trimming the trailer's black flash frames and promotional text cards. Matrix
footage remains copyrighted Warner Bros. material; see
examples/demo/CREDITS.md.
"""

from __future__ import annotations

import hashlib
import subprocess
import sys
import tempfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "examples" / "demo"
URL = "https://archive.org/download/turner_video_2798/2798.mp4"
SHA256 = "2239a850a91525a9172d022aa21c0c24481e260f266d585fa7104ff3c88b6150"
USER_AGENT = "CutEditorDemo/1.0"

# Hand-checked against the source trailer. The cuts skip black flash frames,
# “digitally remastered” cards, and the final cinema-promo card.
SEGMENTS = [
    (49.55, 49.95),  # dojo wide shot
    (50.10, 51.45),  # dojo close fight
    (52.00, 52.90),  # subway punch
    (62.90, 64.20),  # helicopter / rooftop jump
    (65.95, 67.25),  # bullet-time floor pose
    (67.80, 68.35),  # bullet-time leap
    (69.85, 71.25),  # hallway approach
    (71.85, 73.75),  # Neo closeups
    (73.95, 75.15),  # Morpheus rooftop shot
    (75.75, 77.45),  # closing Matrix title
]


def run(command: list[str]) -> None:
    subprocess.run(command, check=True)


def download() -> bytes:
    request = urllib.request.Request(URL, headers={"User-Agent": USER_AGENT})
    with urllib.request.urlopen(request, timeout=90) as response:
        data = response.read()
    digest = hashlib.sha256(data).hexdigest()
    if digest != SHA256:
        raise RuntimeError(f"unexpected Matrix trailer sha256: {digest}")
    return data


def montage_filter() -> str:
    parts: list[str] = []
    concat_inputs: list[str] = []
    for index, (start, end) in enumerate(SEGMENTS):
        parts.append(
            f"[0:v]trim=start={start}:end={end},setpts=PTS-STARTPTS[v{index}]"
        )
        parts.append(
            f"[0:a]atrim=start={start}:end={end},asetpts=PTS-STARTPTS[a{index}]"
        )
        concat_inputs.extend((f"[v{index}]", f"[a{index}]"))
    parts.append(
        "".join(concat_inputs)
        + f"concat=n={len(SEGMENTS)}:v=1:a=1[vcat][acat]"
    )
    parts.append(
        "[vcat]crop=1428:804:246:138,scale=1280:720:flags=lanczos,"
        "fps=30,format=yuv420p[v]"
    )
    return ";".join(parts)


def main() -> int:
    usage = "usage: update-matrix-film.py"
    if "--help" in sys.argv[1:]:
        print(usage)
        return 0
    if len(sys.argv) != 1:
        print(usage, file=sys.stderr)
        return 2
    OUT.mkdir(parents=True, exist_ok=True)
    data = download()
    with tempfile.TemporaryDirectory() as tmp:
        source = Path(tmp) / "matrix-trailer.mp4"
        source.write_bytes(data)
        video = OUT / "matrix-film.mp4"
        run([
            "ffmpeg", "-y", "-v", "error", "-i", str(source),
            "-filter_complex", montage_filter(),
            "-map", "[v]", "-map", "[acat]",
            "-c:v", "libx264", "-preset", "medium", "-crf", "18",
            "-c:a", "aac", "-b:a", "160k",
            "-movflags", "+faststart",
            str(video),
        ])
    print("updated examples/demo/matrix-film.mp4")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
