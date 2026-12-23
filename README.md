<p align="center">
  <img src="assets/cut-logo.svg" alt="Cut logo" width="96">
</p>

<h1 align="center">Cut</h1>

<p align="center">
  <strong>A free, open-source video editor in Rust.</strong><br>
  Multitrack timeline, live composited preview, keyframes, masks, 72 effects, captions, and FFmpeg export — no accounts, no cloud, no telemetry.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
  <a href="https://github.com/yakushevhk/Cut/releases/latest"><img src="https://img.shields.io/github/v/release/yakushevhk/Cut?sort=semver" alt="Latest release"></a>
</p>

![Cut Studio editing the Matrix trailer demo](docs/screenshots/studio-main.webp)

## Why Cut

Cut is a clean-room, local-first nonlinear editor. Everything runs on your machine: the timeline, the compositor, transcription, tracking, and export. There is no sign-in, no usage analytics, no watermark, and no feature locked behind a subscription.

The editing model is inspired by what was reverse-engineered from CapCut, but Cut contains no ByteDance code, assets, keys, or server logic. The goal is the same editing depth as a modern consumer editor, built as software you can read, modify, and own.

The repository ships with a 12-second demo cut from real *Matrix* film-trailer footage — dissolve transitions, a rounded picture-in-picture inset, animated titles, keyframes, the original trailer sound, and a synth bed — so every feature below can be opened, played, and exported immediately. Rights notes: [`examples/demo/CREDITS.md`](examples/demo/CREDITS.md).

Studio's interface is organized like a modern desktop editor rather than a wall of controls: media on the left, a large preview with centered playback in the middle, contextual clip controls on the right, and a compact multitrack timeline underneath. Advanced transition, effect, track, and export options stay one click away without crowding the default editing flow.

## Inside the editor

| Clip inspector | Text and keyframes |
| --- | --- |
| ![Inspector with clip controls](docs/screenshots/studio-inspector.webp) | ![Text editing and keyframe curves](docs/screenshots/studio-text-editing.webp) |

- **Timeline** — multitrack video, audio, text, sticker, and adjustment lanes with filmstrips, waveforms, snapping, ripple/roll/slip/slide edits, compound clips, grouping, freeze frames, reverse, speed ramps, and optical-flow slow motion.
- **Preview** — persistent FFmpeg composition streaming with scrubbing cache, direct layer dragging, composition guides, looped ranges, JKL shuttle, and A/B compare against the ungraded original.
- **Visuals** — transforms, crop, blend modes, masks, chroma key, corner-pin, LUTs, curves, color correction, glitch/VHS effects, stabilization, motion and face tracking, and auto-reframe.
- **Animation** — 42 transition types, keyframed everything, cubic-bezier and eased curves, a visual curve editor with draggable handles, and one-click entrance/exit presets.
- **Audio** — multitrack mixing with volume and pan automation, waveform sync, ducking, EQ, compression, noise reduction, deesser, pitch shift, reverb, loudness normalization, and audio-only export.
- **Text and captions** — titles, lower thirds, shadows and backgrounds, SRT/WebVTT/ASS import/export, word-level auto-captions from local faster-whisper transcription, and local text-to-speech.
- **Export** — MP4/WebM/MOV/GIF, x264/x265/AV1/ProRes/VP9, per-platform presets, one-command YouTube/vertical/square variants, stream-copy passthrough, chapters, embedded captions, and frame sequences.
- **Projects** — human-readable versioned JSON, atomic saves, autosave recovery, portable tar bundles that carry every referenced asset, and EDL/FCPXML/OpenTimelineIO interchange.

## Quick start

Linux is the verified platform. Install Rust stable, FFmpeg, and the native development packages:

```bash
git clone https://github.com/yakushevhk/Cut.git
cd Cut
sudo apt-get install -y ffmpeg pkg-config fonts-inter libasound2-dev cmake g++ libclang-dev \
  libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-dev libxcb-xkb-dev \
  libxcb1-dev libxcb-util-dev libxcb-keysyms1-dev libxcb-image0-dev \
  libxcb-icccm4-dev libxcb-randr0-dev libxcb-xinerama0-dev libxcb-shape0-dev \
  libxcb-xfixes0-dev libxcb-render0-dev libxcb-shm0-dev libxcb-sync-dev \
  libxcb-present-dev libxcb-dri3-dev libxcb-cursor-dev libwayland-dev wayland-protocols
```

Open the bundled Matrix demo in Studio:

```bash
cargo run --bin studio -- examples/demo/demo.project.json
```

Export it from the command line:

```bash
cargo run --bin rustcut -- export examples/demo/demo.project.json /tmp/cut-demo.mp4
```

Run the verification gates:

```bash
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
```

Optional Python tooling for transcription, filler cleanup, and asset regeneration:

```bash
python3 -m pip install -r requirements.txt
```

The command line does everything Studio can: import, validate, analyze, edit, preview, and export projects. `rustcut --help` prints the summary; the full reference is in [`docs/cli.md`](docs/cli.md).

## Documentation

| Document | What it covers |
| --- | --- |
| [Studio manual](docs/studio.md) | Interface tour, editing workflow, keyboard shortcuts, adaptive layout, export |
| [Benchmarks](docs/benchmarks.md) | Startup time, CPU/RSS/PSS use, playback, scrubbing, export throughput, methodology |
| [CLI reference](docs/cli.md) | Every command, export options, edit operations, captions, markers, interchange |
| [Project JSON format](docs/project-format.md) | Schema, timing model, validation, portability, recovery semantics |
| [Architecture](docs/architecture.md) | Preview/export pipeline, compositor, tracking, captioning internals |
| [CapCut feature audit](docs/capcut-feature-audit.md) | What's implemented, local approximations, deliberate non-goals |
| [CapCut model map](docs/capcut-editor-map.md) | Reverse-engineered object/transaction model and how Cut maps to it |
| [Alternative editors](docs/alternatives.md) | Comparison with OpenCut, Shotcut, Kdenlive, and Olive |
| [Contributing](CONTRIBUTING.md) | Test gates, render harnesses, fuzzing, release versioning |
| [Changelog](CHANGELOG.md) | Release history and user-visible fixes |

Media provenance: [demo credits](examples/demo/CREDITS.md) · [showcase credits](examples/showcase/CREDITS.md) · [bundled assets](assets/CREDITS.md) · [Lottie samples](examples/LOTTIE-CREDITS.md)

## Honest limitations

Cut is broad and working, but it is not a one-for-one commercial clone. The wgpu compositor still falls back to CPU for some effects; tracking is local template/face/planar tracking rather than production object tracking; HDR is tone-mapped into BT.709 rather than full scene-referred color management; Windows is not yet a supported target. Cloud generation, marketplaces, accounts, and telemetry are deliberate non-goals, not missing features.

## License

MIT — see [LICENSE](LICENSE). The bundled *Matrix* trailer footage is copyrighted Warner Bros. material included solely as a recognizable editing demo; it is not MIT-licensed stock media and its restrictions are documented in [`examples/demo/CREDITS.md`](examples/demo/CREDITS.md).
