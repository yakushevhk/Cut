#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out_dir="${1:-$repo_root/examples/showcase}"
mkdir -p "$out_dir"

# Synthetic fixtures used by examples/showcase. The colors/endpoints are fixed
# so regeneration does not depend on FFmpeg's random gradient seed.
ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "mandelbrot=size=1280x720:rate=30" \
  -t 4 -pix_fmt yuv420p -c:v libx264 "$out_dir/shot_a.mp4"

ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "gradients=size=1280x720:rate=30:c0=0x6531fe:c1=0xfe3264:x0=0:y0=360:x1=1279:y1=360:speed=0.025" \
  -t 4 -pix_fmt yuv420p -c:v libx264 "$out_dir/shot_b.mp4"

ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "gradients=size=1280x720:rate=30:c0=0xff6a34:c1=0xf6c347:x0=0:y0=360:x1=1279:y1=360:speed=0.025" \
  -t 4 -pix_fmt yuv420p -c:v libx264 "$out_dir/shot_c.mp4"

ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "aevalsrc=0.20*sin(2*PI*220*t)+0.14*sin(2*PI*277.183*t)+0.10*sin(2*PI*329.628*t)+0.07*sin(2*PI*110*t):s=48000:d=8" \
  -af "volume=0.65,afade=t=in:st=0:d=0.15,afade=t=out:st=7.6:d=0.4" \
  -ac 1 -c:a pcm_s16le "$out_dir/shotmusic.wav"

printf 'generated showcase media in %s\n' "$out_dir"
