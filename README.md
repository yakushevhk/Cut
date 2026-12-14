# Cut

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Clean-room open-source Rust video editor — a full nonlinear editor with live preview, multitrack timeline, keyframes, effects, transitions, motion tracking, multicam, and auto-captions. Inspired by the architecture reverse-engineered from CapCut. It does not contain or copy ByteDance proprietary code, assets, telemetry, ads, account enforcement, signing keys, or server logic.

## Cut Studio — native UI

![Animated preview of the demo export — Ken Burns footage with dissolves,
titles and a music bed, exported by the FFmpeg pipeline](docs/screenshots/cut-demo-preview.webp)

The native gpui-kit interface — live composited preview, media bin,
inspector with property sliders, transport, and multi-track timeline.
All screenshots below show the bundled demo project
(`examples/demo/demo.project.json` — cinematic Ken Burns footage with
dissolve transitions, a picture-in-picture inset, animated titles and a
music bed):

Editing the opening section — title over the city skyline, filmstrip
thumbnails in the timeline, markers at section boundaries:

![Cut Studio main window](docs/screenshots/studio-main.webp)

Clip selected — the inspector exposes speed, volume, opacity, transitions,
animation presets, fades and AI tools for the clip:

![Inspector with clip controls](docs/screenshots/studio-inspector.webp)

Text editing — font, size, color, border, shadow and alignment controls
for title clips:

![Text clip editing](docs/screenshots/studio-text-editing.webp)

Picture-in-picture — a rounded-mask inset keyed in over the forest section,
with the end title fading in:

![PiP inset and end title](docs/screenshots/studio-pip-overlay.webp)

Mid-edit on the mountain section:

![Editing the mountain section](docs/screenshots/studio-mountain.webp)

Right-click a clip — split, copy, duplicate, delete, ripple delete, reverse
and enable/disable:

![Clip context menu](docs/screenshots/studio-contextmenu.webp)

Settings — canvas presets for social platforms, frame rate, snapping and
guides:

![Settings overlay](docs/screenshots/studio-settings.webp)

Keyboard shortcut cheat sheet (`?`):

![Keyboard help overlay](docs/screenshots/studio-help.webp)

Run it with:

```bash
cargo run --bin studio -- examples/demo/demo.project.json
```

The exported result of the demo project is checked in at
[`examples/demo/demo-export.mp4`](examples/demo/demo-export.mp4) —
download it to see exactly what the FFmpeg pipeline produces.

An older generated-fractal showcase project lives at
`examples/showcase/showcase.project.json`; it exercises speed ramps and
heavier effect chains and is used in the benchmarks below.

## Benchmarks

Measured on an 8-core Intel Xeon (32 GB RAM, no GPU, ffmpeg 4.4.2, Ubuntu 22.04) with the bundled showcase project — a 10.5s 1280×720@30fps multitrack composition (3 video clips with speed ramps and transitions, picture-in-picture overlay, animated titles, music bed, effects):

| Metric | Value |
| --- | --- |
| Export wall time (cold cache) | **23s** for 10.5s of output (the effect-heavy fractal composition renders slower than realtime) |
| Export CPU utilization | ~380% (parallel segment rendering across cores) |
| Export peak memory (RSS) | **~470 MB** |
| Preview frame render (cached segments) | ~120ms |
| Preview frame render (cold) | ~700ms |
| Studio realtime playback | persistent FFmpeg stream of the full composition (44fps on the 30fps demo), per-frame fallback for scrubbing |

Demo reel (12s real-photo Ken Burns footage, 3 clips with dissolves, PiP inset, titles, music — `examples/demo/demo.project.json`):

| Metric | Value |
| --- | --- |
| Export wall time (cold cache) | **7.5s** (~1.6× realtime — static masks rasterize once and merge instead of re-evaluating per pixel per frame) |

Screen-recording workflow (10s 1500×950 x11grab capture, typical tutorial content — mostly static UI):

| Metric | Value |
| --- | --- |
| Export wall time | **~3s** (~3.3× realtime — static content compresses fast) |
| Exported size | ~190 KB at default quality (input capture ~192 KB) |
| Crop-zoom preview/export parity | 8.6/255 mean abs diff (half-res preview noise floor) |

Export scales near-linearly with core count because segments render in parallel ffmpeg processes; memory stays bounded by the size-capped segment cache rather than growing with project length.

Reproduce with:

```bash
/usr/bin/time -v cargo run --release --bin rustcut -- export examples/showcase/showcase.project.json /tmp/out.mp4
```

## Legacy UI screenshots

The egui research UI (`rustcut_ui`) driving the generated-fractal showcase
project (`examples/showcase/showcase.project.json`, self-contained with
generated media) — the same render pipeline underneath both interfaces:


Composited realtime preview — fractal clip on the main track, rounded-mask picture-in-picture overlay animated by keyframes, and a bordered/shadowed text title, all composited live in the editor:

![Composited preview with overlay, mask, and title](docs/screenshots/editor-composited-preview.webp)

Clip inspector — transform/crop/mask controls, the searchable transition and effect browsers, keyframable properties, voice presets, and look presets for the selected clip:

![Inspector with transition and effect browsers](docs/screenshots/editor-inspector-effects.webp)

Exported result — a frame from the actual H.264 export of the project above (FFmpeg frame-accurate multi-pass pipeline):

![Frame from the exported video](docs/screenshots/exported-frame.webp)


## Linux build prerequisites

Install FFmpeg plus ALSA development files used by the audio playback backend:

```bash
sudo apt-get install -y ffmpeg pkg-config libasound2-dev cmake g++ libclang-dev
```

## Current state

Cut is now a broad working native video editor, though still not a one-for-one CapCut clone.

Implemented:

- versioned JSON projects with canvas/fps validation, markers, chapters, autosave recovery, portable media bundles, project snapshots, and atomic saves
- video/audio/text/sticker/shape/adjustment tracks with track volume automation, solo/mute/visibility/lock, adjustable heights, colors, cross-type z-order, and recursive nested compound clips
- transactional undo/redo editing: move, trim, split, split-all, duplicate, copy/paste, copy/paste full clip attributes, single-track/global ripple delete, ripple insert, overwrite, close gap, roll/slide/slip edits, multi-select/group drag, vertical track moves, freeze frames, adjustable non-blocking scene split, relink media, detach/normalize audio, and frame-accurate snapping/timecode, CMX-style EDL export, simplified FCPXML interchange import/export and simplified OpenTimelineIO import/export
- media bin with ffprobe metadata, thumbnails, waveform extraction/caching, filtering, drag-and-drop import, proxy generation, insert/ripple-insert/overwrite workflows, and loudness measurement
- cubic Bezier/hold/eased scalar keyframes for transforms, opacity, volume, speed, masks, color and text properties
- Optical-flow smooth slow motion retiming for speed below 1x
- rectangle, ellipse, linear, mirror, rounded, star, heart, diamond and editable polygon masks with feather/invert/rotation and CPU-compositor reference semantics
- 42 FFmpeg xfade transition types using center/start/end-aligned handle-aware timing that preserves timeline cuts, including chained transitions and transition handles for speed-ramped clips; transitions on overlay tracks render as crossfades in CPU export, GPU export and scrubbing preview (directional kinds approximate as dissolve off the primary track)
- transforms with anchors, rotation, flips, crop, fit/fill/stretch/blurred-background fill, blend modes, opacity, keyframable perspective corner-pin warping, adjustment layers, keyframable chroma key with spill suppression, auto white balance, LUTs, reusable effect-stack templates, curves, color balance, selective color CMYK correction, temperature/tint, blur/sharpen/noise/pixelate/vignette/denoise, chromatic aberration, mirror, lens distortion, skin smoothing, amplify, edge detect, posterize, camera shake, emboss, scanlines, motion blur/interpolation, echo, and custom FFmpeg filter chains
- two-pass vidstab stabilization plus center/template, frontal-face, and adaptive multi-point planar tracking; rotation-aware tracking can stabilize/auto-reframe the primary clip or attach overlay/text/mask motion to primary-video movement, with a clickable tracking reference point
- multicam angle grouping, automatic audio synchronization, and live angle cutting with keyboard number keys
- constant-speed rate stretching plus speed ramps with piecewise source-time integration, transition-handle support, and reverse speed-ramp preprocessing/export
- composited realtime preview using persistent FFmpeg raw-video streaming, adaptive preview scale, safe guides, RGB histogram scopes, filmstrip thumbnails, waveform lanes, in/out range loop playback, JKL shuttle, reverse playback, scrubbing audio snippets, scrubbed-frame preview caching, and cached rodio audio synchronized to transport direction/speed
- multitrack audio mixing with pan, fades, clip/track/master automation including keyframed pan, waveform synchronization, sidechain ducking, noise gate, deesser, voice enhancement, noise reduction, pitch shift, reverb, chorus/flanger/tremolo/vibrato/distortion, parametric EQ, stereo width, audio echo, bitcrusher, curved audio fades, bass/treble/compressor/loudness effects, overlay-video audio, reverse playback audio, audio-only file export, and black-canvas export of audio-only projects
- auto-reframe (motion-tracked animated crop for vertical conversion), lottie vector animation clips (rlottie-rasterized with alpha), stream-copy passthrough export for pure cuts, screen recording straight into the media bin, network stream (http/rtsp/rtmp) import
- text titles, captions/SRT/WebVTT import/export plus optional local whisper.cpp auto-caption transcription and optional Piper/espeak text-to-speech, lower thirds, alignment, font selection, border/shadow/background/line spacing, and animated fade/slide/pop presets
- social canvas presets, project settings, generated stickers/shapes, freeze-frame image assets, PiP position presets, grid arrangement, export watermarks, marker export and CSV/timecode marker import
- auto-captions from speech (faster-whisper, word-chunked tiktok-style or karaoke one-clip-per-word modes with pop-in animation), ffmpeg-flite text-to-speech narrating text clips onto audio tracks, voice presets (chipmunk/deep/robot/radio), heart/diamond masks, clip color labels, clip rename, duplicate track, relink offline media, loop playback within in/out points, png frame snapshot export, slip editing via alt+arrows, and composition guides with vertical-platform safe zones
- adaptive-resolution persistent composited-stream playback and GPU-layer scrubbing preview by default plus experimental hybrid wgpu compositor/snapshot path with input color normalization, anchor-aware rotation, geometric/fade transition rendering, text alignment, and fade-effect playback including text, visual effects, adjustment layers and recursive compounds, plus FFmpeg export with parallel segment rendering with persistent size-capped cache/resume, cancellation/progress, ranged export, x264/x265/AV1/ProRes/VP9 alpha presets, PCM/AAC/Opus audio, BT.709/BT.2020 metadata, embedded marker chapters, optional soft subtitle streams generated from caption tracks, audio-only WAV/MP3/M4A/AAC output, optional two-pass EBU R128 master loudness normalization, PNG frame sequences and palette-optimized animated GIFs, and snapshot export, plus a parallel cancellable GPU-composited frame-stream export path exposed in the UI using contiguous streamed frame decoding
- native gpui-kit studio UI with project open/save, keyboard shortcuts/help, media bin, interactive timeline, direct preview layer dragging, inspector with a visual keyframe curve editor (easing-aware strips, draggable points and bezier control handles, click-to-insert, per-point easing/delete), mixer, searchable effect/transition browsers, keyframe/effect/mask/transition controls, motion tracking, multicam controls, scopes, before/after compare view, filler-word cutting from transcripts, platform export presets (youtube/tiktok/x/archive), screen recording into the bin, and non-blocking export

Remaining gaps versus a finished commercial editor:

- the wgpu GPU compositor (used by the GPU-layer scrubbing preview and the GPU export path) covers the core transform/opacity/blend/transition/text feature set but is still experimental — a few effect kinds fall back to the CPU pipeline; hardware encoding is not used, frames are GPU-composited and ffmpeg-encoded
- polygon mask point insertion/removal remaps indexed deformation tracks, though some pivot semantics are approximations
- motion tracking includes local template, frontal-face, and multi-point planar tracking, but not production-grade object/pose tracking or occlusion-proof planar solving
- realtime audio playback is cached-mix based rather than a fully sample-accurate incremental audio engine, though export segments are frame- and sample-exact across the timeline
- HDR input is tone-mapped into the BT.709 working space and can be re-encoded with BT.2020 PQ/HLG metadata, but this is not complete scene-referred HDR color management
- no cloud collaboration, template marketplace, generative AI, or account/entitlement system; these are deliberate clean-room non-goals unless implemented as open/user-configured services
- exact CapCut UI, proprietary effect catalog, server interoperability, telemetry, ads, paywalls, and signing/provenance enforcement are not copied

## Build and test

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```

## Run the native UI

```bash
cargo run --bin studio -- examples/demo/demo.project.json
```

Cut Studio is the primary interface — composited streaming preview,
interactive timeline, visual keyframe curve editor, inspector,
compare view and non-blocking export, documented in
[docs/studio.md](docs/studio.md). Scopes, mixer and the deep analysis
tooling live in the egui research UI below. An older egui research UI remains
available at `cargo run --bin rustcut_ui -- examples/showcase/showcase.project.json`;
both share the same render pipeline.

## Run the demo

```bash
cargo run -- demo out/demo.mp4
```

Expected result:

- `out/demo-src.mp4` generated test source
- `out/demo.project.json` serialized project
- `out/demo.mp4` H.264/AAC export, 1280x720 at 30 fps

## Use a project file

```bash
cargo run -- import input.mp4 project.json "Project name"
cargo run -- inspect input.mp4
cargo run -- waveform input.mp4 256
cargo run -- edit project.json split clip-1 4.0 --out edited.json
cargo run -- preview project.json 4.0 frame.ppm
cargo run -- validate project.json
cargo run -- export project.json output.mp4 [START END]
cargo run -- audio-export project.json output.wav
cargo run -- frames-export project.json frames-dir [START END]
cargo run -- snapshot project.json 4.0 frame.png
cargo run -- gpu-snapshot project.json 4.0 gpu-frame.png
cargo run -- gpu-export project.json output.mp4 [START END]
cargo run -- bundle project.json project-bundle.tar.gz
cargo run -- markers-export project.json markers.csv
cargo run -- markers-import project.json markers.csv [project-out.json]
cargo run -- edl-export project.json timeline.edl
cargo run -- otio-export project.json timeline.otio
cargo run -- otio-import timeline.otio project.json
cargo run -- fcpxml-export project.json timeline.fcpxml
cargo run -- fcpxml-import timeline.fcpxml project.json
```

Optional auto captions use a locally installed `whisper-cli`/`whisper.cpp` executable. Set `RUSTCUT_WHISPER_MODEL` to a ggml model, optionally `RUSTCUT_WHISPER_BIN` and `RUSTCUT_WHISPER_LANGUAGE`. Optional text-to-speech uses `espeak-ng`/`espeak` or Piper via `RUSTCUT_PIPER_BIN` plus `RUSTCUT_PIPER_MODEL`.

The generated `out/demo.project.json` is the current schema example.

## Architecture documents

- `docs/architecture.md` — implementation architecture and phase plan
- `docs/alternatives.md` — peer-editor feature research (OpenCut, Shotcut,
  Kdenlive, Olive): what was adopted, what remains
- `docs/capcut-editor-map.md` — reverse-engineered CapCut object/transaction/export model mapped into Cut implementation tickets

## Bundled assets and attribution

- `assets/seeta_fd_frontal_v1.0.bin` — SeetaFace frontal-face detection
  model, BSD-licensed by the VIPL group (see `assets/RUSTFACE-LICENSE`),
  used by the face-tracking features through the rustface crate
- `assets/sounds/`, `assets/stickers/` — procedurally generated by
  `scripts/generate-sounds.sh` / `generate-stickers.py`, license-free
- `examples/confetti.lottie.json` — LottieFiles community asset, see
  `examples/LOTTIE-CREDITS.md`
- everything else in the repository is original MIT-licensed work

## Clean-room boundary

Reverse-engineering is used only to understand architecture and feature decomposition. Cut must remain an original implementation. Do not copy proprietary assets, binaries, source, API credentials, telemetry behavior, ads, paywall enforcement, or server interoperability logic into this project.
