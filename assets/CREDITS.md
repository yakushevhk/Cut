# Bundled asset credits

- `cut-logo.svg` and `cut-logo.png` are original Cut project artwork and are
  distributed under the repository's MIT license.
- `sounds/*.wav` are deterministically synthesized by
  `scripts/generate-sounds.sh` from seeded oscillators/noise; they contain no
  sampled third-party material.
- `stickers/*.png` are procedurally rendered by
  `scripts/generate-stickers.py`; they contain no third-party artwork.
- `seeta_fd_frontal_v1.0.bin` is the frontal-face detector model distributed
  with the `rustface` 0.1.7 crate. Its redistribution conditions are in
  `assets/RUSTFACE-LICENSE`.
- `test-face.jpg` is a cropped regression-test derivative of the face-detection
  example image distributed with the same `rustface` crate. It is used only for
  detector/tracking tests, not as editor stock media.
