<p align="center"><img src="assets/cut-logo.svg" alt="Cut logo" width="112"></p>

# Cut

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Latest release](https://img.shields.io/github/v/release/yakushevhk/Cut?sort=semver)](https://github.com/yakushevhk/Cut/releases/latest)

Cut is a clean-room, open-source nonlinear video editor written in Rust. It combines a native editing interface with a versioned project model, transactional undo/redo, live multitrack compositing, keyframes, masks, effects, transitions, motion tracking, multicam tools, captions, and FFmpeg export.

The project is inspired by the editing model reverse-engineered from CapCut, but it does not contain or copy ByteDance proprietary code, assets, telemetry, ads, account enforcement, signing keys, or server logic.

![Animated demo export](docs/screenshots/cut-demo-preview.webp)

The bundled demo is a 12-second composition cut from real *Matrix* film-trailer footage: the dojo fight, subway hit, helicopter jump, rooftop bullet-time sequence, Neo/Morpheus shots, and closing title, with dissolve transitions, a rounded picture-in-picture inset, animated titles, keyframes, original trailer sound, and a quiet generated synth bed. The rendered output is checked in at [`examples/demo/demo-export.mp4`](examples/demo/demo-export.mp4), with generated [vertical](examples/demo/social-export/vertical-9x16.mp4), [square](examples/demo/social-export/square-1x1.mp4), and [YouTube](examples/demo/social-export/youtube-16x9.mp4) social variants plus a [poster cover](examples/demo/demo-cover.png); provenance and rights notes are documented in [`examples/demo/CREDITS.md`](examples/demo/CREDITS.md).

## Cut Studio

Cut Studio is the primary native interface. Its design is total black: true-black panels, charcoal separation lines, rounded controls, and a restrained phosphor-green accent for focus, selection, transport feedback, waveforms, and primary actions. The interface keeps color out of the chrome so the picture remains the brightest object.

![Cut Studio main window](docs/screenshots/studio-main.webp)

The inspector follows the selected clip and exposes type-appropriate controls for speed, opacity, volume, transitions, animation presets, fades, tracking, effects, masks, text, and keyframes.

![Clip inspector](docs/screenshots/studio-inspector.webp)

Text clips include live content editing, font sizing, color and style presets, plus a visual keyframe curve editor.

![Text editing and keyframes](docs/screenshots/studio-text-editing.webp)

Clip operations are available directly in the timeline through a rounded context menu.

![Clip context menu](docs/screenshots/studio-contextmenu.webp)

The layout is responsive. Side panels shrink first, the transport wraps, and narrow windows keep the export controls, track controls, timeline, and inspector reachable.

| 900 px | 700 px |
| --- | --- |
| ![Studio at 900 px](docs/screenshots/responsive-900px.webp) | ![Studio at 700 px](docs/screenshots/responsive-700px.webp) |

Composition guides, settings, and the built-in shortcut reference use the same dark rounded design.

| Guides | Settings | Shortcuts |
| --- | --- | --- |
| ![Composition guides](docs/screenshots/studio-guides.webp) | ![Project settings](docs/screenshots/studio-settings.webp) | ![Keyboard shortcuts](docs/screenshots/studio-help.webp) |

## Quick start

Linux is the verified desktop platform. The CLI/core are portable Rust where their FFmpeg/host dependencies exist, but Studio helpers currently use Unix paths and X11 screen capture; Windows is not yet a supported target and macOS is not continuously verified.

Clone the repository and install Rust stable, FFmpeg, and the Linux development packages used by the native UI and audio backend:

```bash
git clone https://github.com/yakushevhk/Cut.git
cd Cut
sudo apt-get install -y ffmpeg pkg-config libasound2-dev cmake g++ libclang-dev \
  libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-dev libxcb-xkb-dev \
  libxcb1-dev libxcb-util-dev libxcb-keysyms1-dev libxcb-image0-dev \
  libxcb-icccm4-dev libxcb-randr0-dev libxcb-xinerama0-dev libxcb-shape0-dev \
  libxcb-xfixes0-dev libxcb-render0-dev libxcb-shm0-dev libxcb-sync-dev \
  libxcb-present-dev libxcb-dri3-dev libxcb-cursor-dev libwayland-dev wayland-protocols
```

Run the bundled demo:

```bash
cargo run --bin studio -- examples/demo/demo.project.json
```

Export it from the command line:

```bash
cargo run --bin rustcut -- export examples/demo/demo.project.json /tmp/cut-demo.mp4
```

Run checks:

```bash
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
```

Optional Python tooling for Studio transcription/filler cleanup and asset regeneration scripts:

```bash
python3 -m pip install -r requirements.txt
```

## Editing capabilities

- **Projects:** versioned JSON, atomic saves, autosave recovery, snapshots, portable bundles, markers, chapters, project cover frames, EDL/FCPXML/OpenTimelineIO interchange.
- **Timeline:** multitrack video/audio/text/sticker/adjustment lanes, compound clips, track solo/mute/lock/visibility, snapping, ripple/roll/slip/slide edits, grouping, marquee selection, copy/paste attributes, freeze frames, reverse, speed ramps, optical-flow slow motion.
- **Preview:** persistent FFmpeg composition streaming, adaptive playback, scrubbing cache, filmstrips, waveform lanes, safe-area guides, histogram/scopes in the research UI, direct preview dragging, looped ranges, JKL shuttle, A/B compare.
- **Visuals:** transforms, crop, fit/fill/stretch/blurred backgrounds, blend modes, masks, adjustment layers, chroma key, perspective corner-pin, LUTs, curves, color correction, blur/sharpen/noise/vignette, scanlines, echo, mirror, lens distortion, stabilization, motion tracking, auto-reframe.
- **Transitions and animation:** 42 transition types implemented through native xfade or compatible blend graphs, handle-aware timing, fade/zoom/slide/typewriter and other editable keyframe presets, cubic-bezier/hold/eased keyframes, visual curve editing with draggable handles.
- **Audio:** multitrack mixing, volume/pan automation, waveform synchronization, fades, ducking, noise gate/reduction, deesser, voice enhancement, pitch shift, EQ, compression, reverb, reverse playback, loudness measurement and normalization, audio-only export.
- **Text and captions:** titles, lower thirds, alignment, borders, shadows, backgrounds, SRT/WebVTT/ASS import/export, word-chunked auto-captions, optional faster-whisper transcription in Studio and optional whisper.cpp transcription in the research UI, plus local text-to-speech.
- **Smart tools:** scene split, silence/filler cutting, transcription, text-to-speech, motion/face/planar tracking, stabilization, face blur, auto white balance, uniform-background removal, auto-reframe, beat markers, and transcript-style word captions.
- **Import/export:** media-bin proxies, screen recording, network streams, Lottie clips, MP4/WebM/MOV/GIF/PNG sequence/audio exports, x264/x265/AV1/ProRes/VP9 presets, platform presets, center-crop aspect conversion, one-command YouTube/vertical/square social exports, stream-copy passthrough, ranged export, cancellation and progress.

## Command-line use

```bash
# projects and media
cargo run --bin rustcut -- import input.mp4 project.json "Project name"
cargo run --bin rustcut -- validate project.json
cargo run --bin rustcut -- inspect input.mp4
cargo run --bin rustcut -- bundle project.json project-bundle.tar.gz
cargo run --bin rustcut -- unbundle project-bundle.tar.gz extracted-project

# analysis
cargo run --bin rustcut -- scenes input.mp4 [THRESHOLD]
cargo run --bin rustcut -- beats input.mp4
cargo run --bin rustcut -- silences input.mp4 [THRESHOLD_DB] [MIN_DURATION]
cargo run --bin rustcut -- loudness input.mp4
cargo run --bin rustcut -- waveform input.mp4 [BUCKETS]

# captions, covers, and markers
cargo run --bin rustcut -- captions-export project.json captions.srt
cargo run --bin rustcut -- captions-import captions.srt project.json
cargo run --bin rustcut -- cover-set project.json 4.4
cargo run --bin rustcut -- cover-export project.json cover.png
cargo run --bin rustcut -- markers-export project.json markers.csv
cargo run --bin rustcut -- markers-import project.json markers.csv --out project-with-markers.json

# preview and export
cargo run --bin rustcut -- preview project.json 4.0 frame.ppm
cargo run --bin rustcut -- snapshot project.json 4.0 frame.png
cargo run --bin rustcut -- gpu-snapshot project.json 4.0 frame.png
cargo run --bin rustcut -- export project.json output.mp4 [START END] [--aspect 9:16] [--size 720x1280]
cargo run --bin rustcut -- gpu-export project.json output.mp4 [START END]
cargo run --bin rustcut -- audio project.json [CACHE_DIR]
cargo run --bin rustcut -- audio-export project.json output.wav
cargo run --bin rustcut -- social-export project.json social-out
cargo run --bin rustcut -- frames-export project.json frames-dir [START END]

# interchange
cargo run --bin rustcut -- edl-export project.json timeline.edl
cargo run --bin rustcut -- otio-export project.json timeline.otio
cargo run --bin rustcut -- otio-import timeline.otio project.json
cargo run --bin rustcut -- fcpxml-export project.json timeline.fcpxml
cargo run --bin rustcut -- fcpxml-import timeline.fcpxml project.json
```

Caption import is non-destructive: it creates a fresh text track, normalizes overlapping cue timings, and gives every imported cue a unique clip id.

Studio transcription and filler cutting use `scripts/transcribe.py` and `scripts/fillers.py` with the Python `faster-whisper` package. The tiny model is the interactive default; `WHISPER_MODEL=base` or `small` can be used for filler detection when accuracy matters more than speed. `RUSTCUT_TRANSCRIBE` can point Studio at a compatible transcription script. Studio text-to-speech uses FFmpeg's local flite voice. The legacy research UI additionally supports whisper.cpp (`RUSTCUT_WHISPER_MODEL`, optionally `RUSTCUT_WHISPER_BIN` and `RUSTCUT_WHISPER_LANGUAGE`) and Piper/espeak synthesis (`RUSTCUT_PIPER_BIN`, `RUSTCUT_PIPER_MODEL`).

## Interfaces

Cut Studio is the recommended interface:

```bash
cargo run --bin studio -- examples/demo/demo.project.json
```

An older egui research UI remains available for scopes, mixer experiments, and deep analysis tooling:

```bash
cargo run --bin rustcut_ui -- examples/showcase/showcase.project.json
```

Both interfaces share the same project model, command engine, media analysis, and FFmpeg render pipeline.

## Documentation

- [Cut Studio manual](docs/studio.md) — interface, editing workflow, adaptive layout, keyboard shortcuts, export.
- [Command-line reference](docs/cli.md) — project/media commands, export options, edit operations, captions, markers, and interchange formats.
- [Project JSON format](docs/project-format.md) — schema, timing model, validation, paths, versioning, and recovery semantics.
- [Architecture](docs/architecture.md) — preview/export pipeline and implementation notes.
- [Alternative editor research](docs/alternatives.md) — feature comparison with OpenCut, Shotcut, Kdenlive, and Olive.
- [CapCut model map](docs/capcut-editor-map.md) — reverse-engineered object/transaction model and implementation mapping.
- [CapCut feature audit](docs/capcut-feature-audit.md) — implemented features, local approximations, and deliberate non-goals.
- [Demo media credits](examples/demo/CREDITS.md) — Matrix demo provenance and rights restrictions.
- [Showcase media credits](examples/showcase/CREDITS.md) — synthetic regression-fixture provenance and regeneration.
- [Bundled asset credits](assets/CREDITS.md) — logo, generated sounds/stickers, and face-detection model provenance.
- [Contributing and verification](CONTRIBUTING.md) — test gates, render harnesses, fuzzing, and release versioning.
- [Changelog](CHANGELOG.md) — release history and user-visible fixes.

## Current limits

Cut is broad and working, but not a one-for-one commercial editor clone. CapCut-style cloud generation, avatars, proprietary stock marketplaces, account sharing, and server interoperability are deliberate clean-room non-goals; their local open-source equivalents here are stock stickers/sounds, templates, transcription, speech synthesis, background removal for uniform backgrounds, smart reframing, and multi-platform export. The experimental wgpu compositor still falls back to CPU for some effects; tracking is local template/face/planar tracking rather than production object tracking; audio playback is cached-mix based rather than a fully incremental audio engine; HDR is tone-mapped into BT.709 rather than complete scene-referred color management. Cloud collaboration, marketplaces, telemetry, account enforcement, and proprietary effects remain non-goals.

## License

The Cut source code, documentation, original logo, and procedurally generated sounds/stickers are MIT-licensed; see [LICENSE](LICENSE). Third-party components and test assets keep their own licenses, documented in [assets/CREDITS.md](assets/CREDITS.md), [examples/LOTTIE-CREDITS.md](examples/LOTTIE-CREDITS.md), and [examples/showcase/CREDITS.md](examples/showcase/CREDITS.md). The bundled *Matrix* trailer footage and rendered demo derivatives are not MIT-licensed stock media; their restrictions are documented in [examples/demo/CREDITS.md](examples/demo/CREDITS.md).
