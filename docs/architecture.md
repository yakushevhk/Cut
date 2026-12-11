# Rustcut architecture

Rustcut is a clean-room Rust implementation plan for a CapCut-class video editor. It uses the reverse-engineering archive as architectural evidence, not copied ByteDance code.

## Implemented now

The current implementation is a working native editor foundation rather than only a plan:

1. Project model: canvas, frame rate, video/audio/text/sticker/adjustment track types, nested compound clips, clips, crop, rectangle/ellipse masks, transforms, opacity/volume, blend modes, boundary transitions, keyframe tracks, and effect instances.
2. Timeline operations: add/remove/move/trim/split/duplicate/ripple-delete/slip clips with overlap validation and transactional undo/redo.
3. Native egui application: project open/save, media asset bin with probe metadata and preview proxies, timeline waveform visualization, horizontal/vertical clip dragging with snapping/trimming and a zoomable ruler, inspector editing, keyframe editing, track mute/lock/cross-type z-order, playback transport, asynchronous composited preview, a persistent composited FFmpeg decode stream for realtime multi-clip/multi-layer playback, and background export.
4. Audio foundation: FFmpeg-generated cached project audio mix and rodio playback synchronized to the transport, with graceful video-only fallback when no output device exists.
5. FFmpeg export backend with persistent segment-level cache/resume: trim clips, speed/reverse playback, canvas/fps/pixel-format normalization, crop, rectangle/ellipse masks, basic color effects, chroma key, handle-aware centered xfade transitions (42 FFmpeg xfade types), overlay compositing, normal/add/multiply/screen/overlay blend modes, keyframed overlay position/scale/rotation/opacity, timed text with shadows/backgrounds and keyframed position/scale/opacity, gap filling, and external audio mixing with stereo pan, audio fades, echo/compressor/EQ/loudness effects, and volume automation.
6. Render architecture foundations: CPU reference compositor with blend-mode semantics, logical render-graph construction, dependency ordering, and dirty-cache invalidation primitives.
7. CLI: validate, inspect, waveform, audio mix, import, edit, preview, export, and generate a self-contained demo export.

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

The FFmpeg backend is a correctness-oriented reference backend, not the final realtime compositor. It evaluates the first unmuted non-empty video track as the primary sequential storyboard and composites upper video/image/text layers in a second pass. Overlay transform and opacity keyframes are animated in export; text position keyframes are animated; primary-clip transform animation, text scale/opacity animation, independent z-ordering of the primary/base track itself, Bezier/vector masks, frame-accurate transition handles/overlap alignment, exact CapCut-style transition placement and custom curve parity remain incomplete. The CPU reference compositor already defines normal/add/multiply/screen/overlay semantics for the future incremental renderer.

Projects now use a persistent composited FFmpeg raw-video stream with bounded frame buffering and scrub/edit invalidation, covering multi-clip primary timelines, gaps, overlay layers, blend modes, masks, crop/effects, keyframed overlay transforms, and timed text. This is a major realtime foundation, but it is still decoder/filter-process streaming rather than the final incremental GPU render pipeline. Audio playback uses a cached FFmpeg mix through rodio and restarts from the transport position; it is not yet a sample-accurate incremental audio graph. Validation prevents structurally invalid projects, but codec/container support still depends on the host FFmpeg build.
