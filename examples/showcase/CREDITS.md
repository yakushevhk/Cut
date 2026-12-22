# Showcase media credits

The files in this directory are synthetic regression/demo fixtures created for
Cut. They contain no third-party footage, music, voice recordings, or artwork.
As project-generated fixtures they are distributed under the repository's MIT
license.

- `shot_a.mp4` is FFmpeg's animated Mandelbrot fractal source.
- `shot_b.mp4` is a rotating blue/pink neon FFmpeg gradient.
- `shot_c.mp4` is a rotating orange/yellow sunset FFmpeg gradient.
- `shotmusic.wav` is a procedurally synthesized mono synth pad.

Equivalent replacement fixtures can be regenerated deterministically with:

```bash
bash scripts/generate-showcase-media.sh
```

The Mandelbrot fixture is bit-for-bit reproducible with the FFmpeg/x264 build
used during verification. Gradient compression details can vary slightly with
encoder/platform versions, but duration, resolution, frame rate, colors, and
motion are fixed by the script.
