# Cut architecture

Cut is a clean-room Rust implementation of a CapCut-class video editor. It uses the reverse-engineering archive as architectural evidence, not copied ByteDance code. The serializable document format is documented in [project-format.md](project-format.md).

## Preview/export parity

The scrubbing preview and the export pipeline are verified pixel-by-pixel
against each other; both must stay within codec noise (mean abs diff ~10 or
less on the showcase). Parity coverage, each verified empirically:

- fade in/out effects: preview bakes the fade gain in Rust because ffmpeg's
  fade filter keys off stream timestamps, which single-frame extraction
  zeroes. RGB scaling for the primary layer, alpha for overlays.
- keyframed effect parameters: preview samples every `effect.*` keyframe
  track in Rust at the requested local time and bakes constants, since the
  generated time expressions likewise cannot evaluate against zeroed PTS.
- transitions: the composition flips at the cut point (incoming becomes the
  base, outgoing overlays with inverted alpha) because decoding the outgoing
  clip at or beyond its end produces one frame at most, which ffmpeg 4.4's
  overlay frame-sync cannot composite reliably. Inputs start with black
  keep-alive padding (`tpad` add-mode — clone mode segfaults on few-frame
  inputs), and seeks clamp a full frame before the source out-point because
  accurate-seek discards frames whose pts precedes the target.
- reverse, speed and velocity ramps: source-time mapping is computed in
  Rust (`speed_ramp_source_offset`) and identical on both paths.
- alpha-carrying PNG/image overlays, text titles, masks, adjustment layers,
  gaps (black frames) and blend modes.

Any change to the export segment pipeline must bump `CACHE_SCHEMA_VERSION`
in `src/render/ffmpeg.rs` — the segment cache keys on it, and a stale cache
silently masks pipeline fixes.

## Text overlay routing

Text clips take one of two export paths. Plain static text is drawn with a
direct drawtext pass over the composite (cheap). Text with rotation, a mask,
or crop/mask keyframes routes through the full overlay input chain — a
transparent canvas-sized input the text is rendered onto, then scaled,
rotated, positioned, masked and alpha-modulated like any other layer. The
direct path cannot express masks or crop animation, which is why the
typewriter preset (an anchored rectangle mask widening via mask.width
keyframes) only renders through the input chain. Crop itself cannot clip
overlay layers in place — the cropped layer is re-centered by the overlay
position expressions — so in-place reveals must use masks, not crop.
Animated crop on overlay video uses per-frame crop filter expressions
(the sendcmd approach was inert: command times are clip-local while export
streams run on timeline time).

Preview parity: text overlays with masks, effects or crop render through
the rasterized preview path, where the mask coverage expression evaluates
its keyframe curves at the requested timeline instant substituted as a
constant — a typewriter reveal animates identically in preview and export
(verified: half-revealed at mid-animation in both). Crop and effect
filters on preview text apply as rasterization prefilters in the same
order the media-overlay chain uses, so blurred or pixelated titles
soften identically in both pipelines (regression test
`preview_applies_effects_to_text_clips` measures edge softening).

## Editing workflow coverage

- **Word-by-word karaoke captions** — the words button next to transcribe
  emits one caption clip per spoken word with exact whisper word timings
  (tiktok-style single-word pop-in captions). Short-word durations are not
  clamped upward: a 0.3s minimum used to stretch sub-0.3s words into their
  neighbors, overlap the track, and get the entire caption batch rejected
  by validation — measured as zero clips added before the fix
- **Loop playback within in/out points** — ctrl+l toggles looping; the
  playhead wraps to the in-point when passing the out-point instead of
  stopping (verified: oscillating playhead samples)
- **Clip rename** — the inspector name field is editable; renames coalesce
  into a single undo step per clip and programmatic sync cannot feedback-
  loop into spurious edits
- **PNG frame snapshot** — png in the export format cycle renders the
  exact playhead frame at full canvas resolution
- **Duplicate track** — ⧉ in the track header clones the lane with all
  clips (ids remapped) one position down

- **Fit modes in the inspector** — fit / fill / blur-fill / stretch cycle
  per clip; blur-fill replaces letterbox black with a blurred copy of the
  video itself (vertical phone footage in landscape timelines)
- **Optical flow toggle and flip buttons** — smooth slow-motion
  interpolation and horizontal mirroring are one click per clip. Flip is
  applied exactly once in the clip filter chain; the transform graph
  deliberately does not re-apply it (a double application used to cancel
  the mirror entirely — regression test `export_flip_horizontal_actually_mirrors`)
- **Clip color labels** — swatch row in the inspector; under the
  total-black design system the timeline renders labels as perceptually
  dimmed luminance steps, so differently-labeled clips still scan
  distinctly without becoming bright interface chrome
- **Text-to-speech** — the tts button narrates a text clip through ffmpeg
  flite, persists the wav next to the project file, and drops it on an
  audio track aligned to the text position
- **Voice presets** — chipmunk / deep / robot / radio one-click effect
  chains for audio clips (pitch shift, bitcrusher+vibrato, eq+distortion)
- **Slip editing** — alt+left/right shifts the source window inside a
  fixed timeline span (pro-NLE slip), one frame per keypress
- **Track volume** — audio track headers carry a cycle button
  (100/50/25/150%) next to mute/solo/lock/ducking
- **Relink missing media** — clips whose source file vanishes render red
  with an "(offline)" badge, and selecting one surfaces a relink button
  at the very top of the inspector; relinking repoints every clip that
  referenced the missing path in one undoable step
- **Full effect palette** — every implemented effect kind is reachable from
  the inspector, including glitch, vhs, emboss, scanlines, and lens distortion
- **Heart and diamond masks** — implicit-curve heart and polygonal
  diamond join rectangle/ellipse/linear/mirror/rounded/star/polygon in
  both the ffmpeg export path and the CPU compositor

## Studio libraries and captioning

- **Bundled libraries in the media bin** — procedurally generated
  MIT-licensed assets: ten synthesized SFX (`scripts/generate-sounds.sh`) and eight PIL-rendered
  sticker shapes (`scripts/generate-stickers.py`), one click drops them at
  the playhead through the standard probe-aware import path
- **Auto-captions from speech** — the inspector transcribe button extracts
  the clip's used audio range, runs faster-whisper in the background
  (`scripts/transcribe.py`, tiny model on CPU), and lands word-chunked
  caption clips (2-4 words, split on pauses/punctuation) on a fresh text
  track exactly at the clip's timeline position; captions carry a scale
  pop-in as ordinary editable keyframes
- **Caption formats** — srt/vtt/ass import and export, ASS with Format-
  directed field parsing, override-tag stripping and \N normalization
- **Composition guides** — cycling preview overlays: thirds grid, center
  crosshair, vertical-platform safe zones (right rail ~15%, bottom ~22%)
- **Social canvas presets** — one-click 16:9 / 9:16 / 1:1 / 4:5 cycling
- **Per-keyframe easing UI** — the curve editor header cycles linear,
  ease-in/out/in-out, bezier and hold on the keyframe nearest the playhead
- **Tape pitch** — per-clip maintain_pitch toggle: off repitches audio
  tape-style with rubberband in all three speed paths

## Implemented now

The implementation is a broad working native editor rather than only a plan:

1. Project model: canvas/frame-rate validation, video/audio/text/sticker/adjustment tracks, recursive compound clips, markers, crop, multiple mask shapes, transforms/anchors/flips, opacity/volume/pan, blend modes, transitions, scalar keyframes with easing/Bezier/hold, effect instances, grouping, multicam groups, track/master automation, ducking, and fit modes.
2. Timeline operations: transactional undo/redo for move/trim/split/split-all/duplicate/copy/paste/delete/ripple-delete/ripple-insert/overwrite/close-gap/roll/slide/slip/freeze-frame/scene-split/relink/detach-audio/group/multicam edits, multi-select group dragging, frame snapping, autosave recovery, portable bundles, and atomic project writes.
3. Cut Studio (gpui application, primary UI): dock layout with media bin, preview, timeline and inspector; per-point keyframe editor with drag/bezier handles/easing cycling; control channel automation surface (see below); A/B compare view; composition guides; platform export presets; auto-reframe; filler-word cutting; bundled SFX/sticker/lottie libraries. The earlier egui shell (`rustcut_ui` binary) remains as a research UI with the deeper analysis tooling: filtering, metadata, thumbnails, proxies, waveform lanes, optional whisper.cpp auto captions and Piper/espeak text-to-speech, drag-and-drop import, interactive horizontal/vertical timeline editing, zoom/pan/ruler/markers, track controls, inspector, keyframe/effect/mask/transition editors, mixer, shortcut help, safe guides, histogram scopes, adaptive-quality composited preview, background cancellable export with progress, motion tracking, multicam cutting, loop playback, and JKL shuttle.
4. Preview/audio: persistent composited FFmpeg raw-video streaming for primary sequences, gaps, transitions, overlays, text, effects, masks, blend modes and keyframes; cached project audio playback through rodio, including reverse shuttle direction. Audio mixing supports pan, fades, automation, sidechain ducking, noise gate/deesser/voice cleanup/noise reduction/pitch/reverb/EQ/compressor/loudness effects and overlay-video audio.
5. FFmpeg export: persistent segment-level cache/resume, stream-copy passthrough for pure cuts, cancellation/progress, ranged export, speed/reverse/speed ramps, centered handle-aware xfade transitions, gap filling, canvas/fps/pixel-format normalization, crop/fit/transforms, masks, adjustment layers, LUT/curves/color correction/chroma-key/spill/denoise/custom filters, overlays, timed/animated text, external audio mixing, master automation post-processing, x264/x265/AV1/ProRes/VP9 presets, BT.709/BT.2020 metadata, chapters, audio-only output, frame sequences, and snapshots.
6. Automation/analysis: two-pass vidstab stabilization plus normalized-template center tracking, Rustface/SeetaFace frontal-face tracking, and multi-point planar tracking that can stabilize primary footage, drive overlay/text transforms or masks, and animate corner-pin warps from primary-video motion.
7. Render architecture foundations: CPU reference compositor plus an experimental wgpu layer compositor for the future incremental renderer, logical render-graph construction, dependency ordering, cache invalidation, and persistent render-segment caching.

## Studio realtime preview architecture

The studio's playback path, and why it is shaped the way it is:

- **Persistent stream first.** One long-lived ffmpeg decoder streams the
  full composition — transitions, overlays, text — as rawvideo through
  the same filter graph export uses, so playback cannot diverge from
  output. The consumer keeps only a small realtime lookahead, leaving the
  bounded channel full enough to apply backpressure instead of letting the
  decoder render arbitrarily far into the future. Per-frame rendering remains
  as the fallback for random access: scrubbing, reverse shuttle, accelerated
  playback and compare view, where ordered streaming cannot serve the access
  pattern. That fallback is disabled during normal-speed forward playback so
  it does not duplicate the persistent stream's compositing work.
- **Positioning discipline.** ffmpeg's rawvideo muxer fills pts gaps by
  cloning the first frame, which used to freeze the head of the stream
  for seconds — every pipeline stage that introduces offset timestamps
  must pass through `setpts=PTS-STARTPTS`. Segment skipping for fast
  mid-timeline starts is exact in projects with transitions because
  handle/padding arithmetic accounts for xfade overlap windows; when it
  cannot be exact, the stream starts from zero and the player runs
  catch-up at ~1.5x rather than risking wrong frames.
- **Generation-based frame routing.** Preview requests race freely; a
  generation counter discards stale renders so the cache only fills
  forward. Random-access preview renders currently use half-resolution
  preview scale to keep scrubbing interactive.
- **Suspend/resume instead of restart.** Pausing SIGSTOPs the stream
  process and resuming SIGCONTs it — play/pause is instant and no decode
  position is lost. Rebuilds only happen on discontinuity (scrub, edit,
  rate change).
- **Control channel.** A loopback-only TCP listener (127.0.0.1:7899) is
  the automation surface: `scrub`, `play`, `select`, `export`, `state`
  drive the UI end-to-end without input injection, and `state` dumps
  machine-checkable ground truth — pixels lie (frozen compositors show
  stale frames) but state does not. Connections are serial, so a client
  that never closes blocks later commands; the harness always uses
  `nc -q 1`.
- **Compare view.** The A/B split renders one frame twice — left without
  effects/adjustments, right fully graded — through the same cache
  pipeline, so the comparison is of identical pixels apart from grading.

## Performance-critical export optimizations

- **Static mask fastpath.** `geq` coverage expressions re-evaluate per
  pixel per frame and dominated export cost (measured 76% of wall time).
  Static masks are pre-rasterized once into a looped single-frame input
  and merged with `alphamerge` — pixel-identical output at ~3.4x export
  speedup on the demo reel. On alpha-carrying inputs (text, lottie,
  alpha codecs) the multiplicative path `extractplanes+blend+alphamerge`
  is ~6.7x faster than `geq` with exact multiply semantics. Animated or
  cropped masks stay on the per-pixel `geq` path.
- **Segment cache.** Unchanged clips never re-render across exports;
  keyed by `CACHE_SCHEMA_VERSION`, which must bump on any pipeline
  change or stale segments silently mask fixes.
- **Lottie rasterization.** Vector animations rasterize once per file
  (content-hash keyed) at up to 2x the source size — free vector
  sharpness when scaled up on larger canvases — into a lossless qtrle
  intermediate with alpha, then stream as ordinary media.

## CapCut-derived target architecture

The reverse-engineered CapCut implementation separates orchestration from rendering:

- Java/Kotlin layer: UI state, draft/project ownership, account/entitlements, telemetry, file locations, and invocation of generated bindings.
- SWIG/middlebridge layer: typed editor objects and numeric native pointers.
- Lyra session layer: session lifecycle, draft transactions, synchronous/asynchronous invocation, static/global session ids.
- Native engine: actual timeline evaluation, composition, effects, frames, muxing/encoding.
- Export layer: entitlement/watermark gates, parameter construction, progress UI, native render/mux execution, provenance metadata.

Cut preserves that separation conceptually while replacing implementation details with safe Rust boundaries. The current implementation is still one Cargo package, so these names describe logical boundaries rather than published crates:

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
rustcut-app / studio
  desktop UI shell, preview, inspector, timeline widgets
```

## Phase plan

> Historical record: phases 0-4 are implemented, and much of 5-6 exists
> in the ffmpeg-backend and studio forms described above. The plan is
> kept because it explains why the crate boundaries look the way they do.

### Phase 0 — vertical slice (foundation)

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
- Reverse-engineered protocol data may inform interoperability research, but Cut itself must remain an original implementation.
- Cloud sync/collaboration should use open protocols or explicitly user-configured backends.

## Current correctness boundary

The FFmpeg backend is the production-capable reference backend: it composited-exports layered projects, handles transitions, speed ramps including reverse preprocessing, audio ducking/automation, overlays, text, masks, chroma key, color filters, HDR metadata, frame sequences, and ranged output. It is still CPU/filtergraph oriented rather than an incremental GPU compositor, so very long/multilayer projects have higher render cost than a commercial engine.

Realtime preview uses the same composited filtergraph architecture as export through a persistent raw-video stream. This gives good semantic parity, but scrubbing and playback performance depend on host CPU, codec, resolution, filter complexity, and adaptive preview scale. The hybrid wgpu path composites decoded layers with anchor-aware transforms, input color normalization, geometric/fade transitions, text alignment, effects, adjustment layers, and recursive compounds; GPU export streams contiguous frame ranges through persistent decoders before frame composition.

Known approximation areas:

- vector mask point deformation is keyframeable by point index, with indexed tracks remapped when points are inserted or removed
- motion tracking is local grayscale normalized-template/frontal-face/multi-point planar tracking, not production-grade object/pose tracking or occlusion-proof planar solving
- audio playback/export are filtergraph based and not yet sample-accurate incremental graph evaluation
- speed ramps use short constant-speed chunks, although chunk boundaries are chosen from exact piecewise source-time integration
- HDR input is tone-mapped into the BT.709 working space before BT.709 or BT.2020 output; this is consistent baseline color management, not a full scene-referred HDR pipeline
- hardware encoders, zero-copy production GPU compositing, collaborative/cloud services, generative AI/cloud recognition, and exact proprietary CapCut effect parity remain future/open-ecosystem work

Validation prevents structurally invalid projects, but codec/container/filter support depends on the host FFmpeg build. The CPU reference compositor remains the semantic oracle for blend/mask/compositing behavior as a future incremental renderer is introduced.
