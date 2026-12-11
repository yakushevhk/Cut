# Rustcut architecture

Rustcut is a clean-room Rust implementation plan for a CapCut-class video editor. It uses the reverse-engineering archive as architectural evidence, not copied ByteDance code.

## Implemented now

The first vertical slice intentionally covers a small but real editing path:

1. Project model: canvas, frame rate, video/audio/text track types, clips, transforms, opacity/volume, keyframe tracks, effect instances.
2. Timeline operations: add/remove/move/trim/split clips with overlap validation.
3. Command engine: snapshot-based undo/redo.
4. Project serialization: versioned JSON.
5. FFmpeg export backend: trim clips, speed adjustment, normalization to canvas/fps/pixel format, per-clip basic color effects, audio volume/tempo normalization, timeline gaps, simple picture-in-picture/video overlays, concatenated MP4 export.
6. CLI: validate, export, and generate a self-contained demo export.

## CapCut-derived target architecture

The reverse-engineered CapCut implementation separates orchestration from rendering:

- Java/Kotlin layer: UI state, draft/project ownership, account/entitlements, telemetry, file locations, and invocation of generated bindings.
- SWIG/middlebridge layer: typed editor objects and numeric native pointers.
- Lyra session layer: session lifecycle, draft transactions, synchronous/asynchronous invocation, static/global session ids.
- Native engine: actual timeline evaluation, composition, effects, frames, muxing/encoding.
- Export layer: entitlement/watermark gates, parameter construction, progress UI, native render/mux execution, provenance metadata.

Rustcut should preserve that separation while replacing implementation details with safe Rust boundaries:

```text
rustcut-core
  project model, timeline algebra, commands, validation, serialization
rustcut-compose
  frame evaluation graph, transforms, blending, effect graph, keyframes
rustcut-media
  demux/decode/encode abstraction; ffmpeg backend first, native Rust/media crates later
rustcut-audio
  sample graph, mixing, resampling, fades, effects
rustcut-render
  GPU abstraction: wgpu compute/render passes, CPU fallback
rustcut-export
  render scheduler, encoder/muxer abstraction, progress/cancellation/checkpoints
rustcut-app (future)
  desktop UI shell, preview, inspector, timeline widgets
```

## Phase plan

### Phase 0 — vertical slice (current)

- FFmpeg-backed export of a valid project.
- Multi-clip sequence on a primary video track.
- Basic color effects and clip speed/volume.
- Deterministic project JSON and undoable timeline editing.

### Phase 1 — editing core parity foundation

- Rational time instead of floating-point seconds at API boundaries.
- Track lanes, magnetic/ripple edits, roll/slip/slide edits.
- Clip groups, linked audio/video, compound clips, markers.
- Asset registry, media metadata/probing, proxies, cache invalidation.
- Full command inverse operations rather than snapshot-only undo.

### Phase 2 — compositor

- Correct z-order compositing semantics and simultaneous overlapping source evaluation.
- Transform rotation/anchor/crop/rounded masks.
- Alpha blend modes, opacity keyframes, easing curves.
- Full text/sticker/shape styling and vector rasterization.
- CPU reference renderer and wgpu renderer.
- Effect graph with pass dependencies and intermediate frame caching.

### Phase 3 — audio engine

- Per-clip sample extraction and caching.
- Equal-power/crossfade transitions, gain envelopes, pan, fades.
- Sample-accurate multi-track mixing, loudness normalization, audio effects.
- Correct source-time/frame alignment for nested speed curves and reverse playback.

### Phase 4 — effects and templates

- Color correction, curves, LUTs, blur/sharpen/noise.
- Chroma key, masks, motion tracking hooks.
- Transitions: dissolve, wipe, slide, zoom, glitch.
- Template serialization and reusable effect stacks.

### Phase 5 — professional export

- Segment/chunk rendering with crash recovery.
- Hardware encode abstraction: VideoToolbox, MediaCodec, NVENC, VAAPI.
- HDR/color-space metadata, alpha formats, variable frame rate handling.
- WAV/MP4/MOV/WebM muxing presets.
- Watermark/provenance plugins as explicit user-controlled modules, not hidden enforcement.

### Phase 6 — application shell

- GPU preview with frame cache and adaptive quality.
- Timeline UI with snapping, thumbnails, waveforms, scrubbing.
- Inspector for transforms/effects/keyframes.
- Import/export, autosave, recovery, keyboard shortcuts.

## Explicit non-goals for clean-room implementation

- No copying of ByteDance proprietary code, assets, signing keys, private API client behavior, telemetry, ads, paywalls, or account enforcement.
- Reverse-engineered protocol data may inform interoperability research, but Rustcut itself must remain an original implementation.
- Cloud sync/collaboration should use open protocols or explicitly user-configured backends.

## Current correctness boundary

The FFmpeg backend is not yet a full compositor. It evaluates the first unmuted video track as a sequential storyboard, fills gaps, and applies simple overlay clips in a second pass. It does not yet preserve exact z-order interactions between every overlapping primary/upper-layer source, animate keyframes, rotate overlays, render transitions/masks, or perform sample-accurate/fade-aware audio mixing. Basic additional audio clips are mixed with delay, volume and tempo normalization; basic timed text is rendered through FFmpeg drawtext with limited styling. The validation layer prevents structurally invalid projects but cannot guarantee every codec/container combination supported by a host FFmpeg build.
