# Changelog

## v0.2.0 — total-black Studio and Matrix demo refresh (2026-12-22)

### Interface and demo
- Total-black rounded Studio design system with phosphor-green feedback,
  responsive layouts verified at desktop, 900px and 700px widths, and a new
  original Cut logo embedded in the application and documentation
- Demo rebuilt from real *Matrix* film-trailer footage with a reproducible
  archive-download/verification script, poster cover, animated documentation
  preview, and YouTube/vertical/square social exports
- Documentation refreshed across README, Studio manual, a complete CLI
  reference, architecture notes, CapCut feature audit, demo credits, asset
  credits, and screenshots

### Editing and export
- Project schema versioning is now enforced on load: older files normalize
  through serde defaults while files written by a newer unsupported schema are
  rejected explicitly instead of being silently misread
- Project cover-frame model, Studio cover controls, CLI cover set/export
- SRT/WebVTT/ASS caption export in CLI and Studio; caption import now uses a
  fresh non-overlapping caption track, normalizes overlapping cue timings, and
  assigns unique clip ids on repeated imports
- Local uniform-background removal implemented as editable chroma-key analysis
- `--aspect W:H` center-crop export conversion and one-command multi-size
  `social-export`
- Portable bundle/unbundle fixed for projects containing text clips with empty
  asset paths; unbundling no longer leaves duplicate `.bak` project files
- `markers-import --out` now writes the requested file instead of treating the
  flag as a literal output path
- CLI `cut-silence` uses collision-free clip ids, so silence-cutting multiple
  clips in one project no longer creates duplicate timeline objects
- CLI `inspect`/`import` accept still images through lenient probing; imported
  images are typed as image clips and receive a usable five-second default
  duration instead of failing on their missing container duration

### Correctness and cleanup
- Masked alpha-carrying image overlays export correctly: the coverage mask is
  probed leniently at still-image dimensions and the source stream is split
  before alpha multiplication instead of reusing a consumed filtergraph pad
- Randomized export fuzz harness repaired for repository-relative media,
  inherited tracks, and duplicate transition ids; deterministic seed runs are
  documented for contributors
- Project JSON schema, timing model, portability/recovery behavior, and
  validation invariants are documented in `docs/project-format.md`
- Manual render-catalog harnesses now sweep the complete
  blend/effect/transition model catalogs instead of stale partial lists, and
  are documented for contributors
- Generated noise-based sound effects now use fixed FFmpeg noise seeds, making
  asset regeneration byte-reproducible
- Optional transcription/filler scripts now provide clean `--help`, arity,
  mode, and numeric time-range validation instead of argument tracebacks
- Waveform peak extraction handles `i16::MIN` without overflow
- Settings-overlay clicks no longer fall through and close the overlay while
  using its controls
- Legacy research-UI waveform contrast aligned with the total-black theme
- Original procedurally generated confetti Lottie asset replaces the unclear
  third-party LottieFiles example; regeneration script included
- Obsolete GPU `.raw` artifacts and the hard-coded broken probe example removed

## v0.1.0 — first public release (2025-12-14)


Everything, because this is the first tagged release. Highlights:

### Cut Studio (native gpui UI)
- Realtime streaming preview: persistent FFmpeg decoder streams the full
  composition through the export filter graph; suspend/resume pause;
  generation-routed frame cache; per-frame fallback for scrubbing,
  reverse shuttle and compare view
- Multitrack timeline with drag/trim/split/ripple/roll/slide/slip,
  snapping, marquee select, ruler minute labels and playhead flag
- Visual keyframe editor: draggable points, bezier handles, per-keyframe
  easing, insert-on-curve, whole-drag single undo
- A/B compare view for color grading, composition guides, social canvas
  presets
- Monochrome professional design system
- Control channel automation surface (loopback TCP) used for end-to-end
  verification

### Editing engine
- 69 effects (color, LUTs, curves, chroma key, glitch/VHS family,
  23 audio effects), transitions with handle-aware xfade timing,
  9 mask shapes with keyframed feathering/inversion
- Motion/face/planar tracking, auto-reframe for vertical conversion,
  stabilization (two-pass vidstab)
- Auto-captions (faster-whisper), filler-word cutting, silence cutting,
  beat detection, karaoke word captions, text-to-speech
- Lottie vector animation import, compound clips, multicam, relink,
  freeze frames, speed ramps with exact source-time integration
- Transactional whole-project undo with validation-before-swap

### Export
- FFmpeg pipeline: segment cache, stream-copy passthrough, ranged
  export, x264/x265/ProRes/VP9, BT.709/BT.2020, chapters, subtitles,
  two-pass loudness, frame sequences, GIF, audio-only
- Static-mask fastpath (measured 3.4× export speedup, pixel-identical;
  6.7× on alpha inputs), platform presets (youtube/tiktok/x/archive)

### Interchange
- OpenTimelineIO, Final Cut Pro XML, CMX3600 EDL import/export,
  srt/vtt/ass captions
