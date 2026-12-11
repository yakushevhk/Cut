# rustcut

Clean-room Rust video-editor engine inspired by the architecture reverse-engineered from CapCut. It does not contain or copy ByteDance proprietary code, assets, telemetry, ads, account enforcement, signing keys, or server logic.


## Linux build prerequisites

Install FFmpeg plus ALSA development files used by the audio playback backend:

```bash
sudo apt-get install -y ffmpeg pkg-config libasound2-dev
```

## Current state

This is a working first vertical slice, not a finished CapCut replacement.

Implemented:

- versioned JSON project model
- canvas/fps validation
- video/audio/text/sticker/adjustment tracks with time-ranged adjustment-layer effect rendering
- nested compound clips rendered recursively, plus clips with timeline/source timing, speed, transform, opacity, volume, effects, keyframes
- overlap validation
- transactional commands with undo/redo, including move/trim/split/delete/duplicate/ripple-delete/slip
- scalar keyframe interpolation with linear/cubic easing/hold
- CPU reference RGBA compositor primitive with center-relative transforms, source-over alpha blending, and normal/add/multiply/screen/overlay blend-mode semantics
- render-graph node/dependency/cache-invalidation foundation plus deterministic logical project graph construction
- ffprobe-backed media inspection plus user-triggered preview proxy generation, asynchronous waveform extraction/caching, media asset bin with metadata/reinsertion, and one-command media import
- non-destructive JSON project editing through CLI operations for split/move/trim/opacity/volume/remove/ripple-delete/slip
- configurable FFmpeg export backend with persistent segment-level render caching/resume (codec/preset/CRF/audio codec/bitrate/pixel format)
  - trims and concatenates clips
  - fills timeline gaps
  - normalizes canvas, fps, pixel format, audio rate/channels
  - applies clip speed/reverse playback, volume, rectangle/ellipse masks, brightness/contrast/saturation/blur/sharpen/grayscale/sepia/invert/hue/vignette/noise/pixelate/LUT/chroma-key/fades
  - renders video/image overlays with crop/effects, normal/add/multiply/screen/overlay blend modes, plus keyframed position/scale/rotation/opacity
  - renders timed text overlays with editable content/font size/color/border/shadow/background/line spacing and keyframed position/scale/opacity
  - mixes additional audio clips with delay, stereo pan, audio fade-in/out plus echo/compressor/bass/treble/loudness effects, static/keyframed volume automation, and tempo normalization
- CLI demo that generates source media and exports a real MP4
- initial native egui timeline UI with project open/save/autosave recovery, interactive horizontal/vertical clip dragging with edge snapping plus zoomable ruler/selection, inspector sliders/effect/transform/crop/keyframe/transition controls/text styling, split/delete/duplicate/ripple-delete, undo/redo, play/pause transport and editor keyboard shortcuts, asynchronous composited video/text/overlay preview plus a persistent FFmpeg decode stream for realtime multi-clip/multi-layer playback, timeline waveform/video-thumbnail visualization plus snap-aware markers, cached mixed project-audio playback with volume automation/pan through rodio, and non-blocking background export trigger

Not implemented yet:

- independent z-ordering of the primary/base track itself (non-primary video/image/text layers are composited in project track order with transactional z+/z- controls)
- arbitrary transform order and Bezier/vector masks; rectangle/ellipse masks are implemented in the model, CPU reference compositor, UI, and FFmpeg export.
- complete animated keyframe rendering for every layer type (primary-clip and video/image overlay transform/opacity plus text position/scale/opacity are implemented; easing parity, vector curves, and per-property edge cases remain limited)
- exact CapCut-style transition placement/custom curve parity (transitions now use centered handle-aware xfade semantics that preserve timeline duration, with freeze/silence padding when source handles are unavailable)
- hardware encoding
- compound-clip editing UI and full CapCut feature parity

## Build and test

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```

## Run the native UI

```bash
cargo run --bin rustcut_ui -- out/demo.project.json
```

The UI preview is currently an approximate asynchronous composited video/text/overlay preview plus a persistent FFmpeg decode stream for realtime multi-clip/multi-layer playback. The Export button uses the full FFmpeg render pipeline.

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
cargo run -- export project.json output.mp4
```

The generated `out/demo.project.json` is the current schema example.

## Architecture documents

- `docs/architecture.md` — implementation architecture and phase plan
- `docs/capcut-editor-map.md` — reverse-engineered CapCut object/transaction/export model mapped into Rustcut implementation tickets

## Clean-room boundary

Reverse-engineering is used only to understand architecture and feature decomposition. Rustcut must remain an original implementation. Do not copy proprietary assets, binaries, source, API credentials, telemetry behavior, ads, paywall enforcement, or server interoperability logic into this project.
