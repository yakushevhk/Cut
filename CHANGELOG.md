# Changelog

## Unreleased — Studio polishing pass

- Projects with a saved cover frame now open at that representative frame, while blank projects start at zero; reopening a project reliably renders the frame even when an older preview render was still in flight.
- Startup and File → New now use the same editable 1920×1080 blank project with video and audio lanes.
- Text and clip-name inspector fields are labeled and stay synchronized across selection, control automation, and undo without creating no-op undo steps.
- Help, settings, and export dialogs adapt to narrow windows; project switches close stale transient overlays.
- Undo/redo toolbar buttons disable when there is no history, playback on an empty timeline explains why it cannot start, and empty exports show a warning plus a disabled action.
- Export format choices are authoritative for missing or mismatched output extensions. GIF export through Studio now uses the correct two-pass palette pipeline with cancellation cleanup, and MP3 quality maps to 96k/160k/256k bitrate.
- Export dialogs hide irrelevant controls for audio-only and still-image outputs; caption export refuses early when the timeline has no captions.
- Narrow media libraries keep sound and sticker names legible, media rows ellipsize instead of clipping, and timeline clip labels use ellipsis rather than wrapping.
- The shortcut reference now receives a bounded height, uses responsive column widths, wraps descriptions instead of clipping them, and scrolls correctly in compact windows.
- `rustcut validate` now accepts structurally valid empty projects that Studio can edit, while export paths still reject empty timelines.

## v0.3.0 — Studio product redesign (2026-12-23)

- The GPUI Studio interface is rebuilt around a cohesive dark slate design
  system with layered panels, consistent radii, readable type, full Lucide
  iconography, and a new Cut logo.
- The workspace is simplified into clear product surfaces: a focused title
  bar, card-based media library, centered playback transport, timeline editing
  toolbar, streamlined track headers, sectional inspector, and centered
  settings/help/export dialogs.
- Timeline track chrome now keeps only everyday controls visible; solo,
  ducking, reordering, and duplication live in a per-track action menu.
- Inspector transition and effect browsers are collapsible, keeping common
  clip editing compact while preserving the full effect and transition catalog.
- Export is a dedicated modal workflow with format, quality, resolution,
  platform, range, passthrough, and volume controls; running exports report
  progress in the status bar and can be cancelled.
- Context menus are icon-based, clamped inside the window, and include paste;
  help and settings are modal references instead of fragile edge popovers.
- Saving a new project now opens a Save As prompt instead of stopping at a
  missing-path status message.
- Export cancellation now also stops the long compositing pass and removes
  the incomplete intermediate output instead of finishing the export anyway.
- Newly added effects start with their editable default parameters, so the
  inspector immediately exposes useful controls.
- Marquee selection is finalized even when the scrollable timeline does not
  receive the mouse-up event directly.
- Built-in sticker insertion uses sticker tracks, and automatic track+clip
  insertion is a single undoable action.
- Narrow windows collapse the media library into a true icon rail instead of
  clipping full-width cards.
- Normal-speed playback no longer duplicates the persistent preview stream
  with per-frame FFmpeg prefetch renders, and the stream applies realtime
  backpressure instead of decoding arbitrarily far ahead.
- Audio-output initialization now backs off after failure, so machines without
  an audio device do not reinitialize ALSA/PulseAudio on every playback tick.
- Filmstrip disk caches record their extraction stride, avoiding repeat
  synchronous ffprobe work while rendering the timeline.
- A reproducible Studio benchmark harness measures startup, idle, playback,
  scrubbing, warm-idle, export throughput, CPU, RSS, and PSS; the methodology
  and reference results are documented.
- Documentation and screenshots are updated for the redesigned interface.

## v0.2.2 — documentation and presentation polish (2026-12-22)

- The README is rewritten as a product page: positioning, feature summary,
  quick start, documentation index, and honest limitations instead of a
  specification dump.
- All Studio screenshots are retaken at a consistent 1280×800 canvas on the
  real Matrix demo footage: main window, inspector, text/keyframes, context
  menu, guides, settings, shortcuts overlay, and both responsive widths.
- The Studio manual is reorganized into a proper user guide: interface tour
  table, editing workflow, playback behavior, inspector reference, and a
  compact shortcut table.
- No runtime behavior changes; library and integration test suites are
  unchanged from v0.2.1.

## v0.2.1 — audit correctness and interface polish (2026-12-22)

- Splitting a clip near its end now clamps the inherited outgoing transition
  to the shortened right half, so manual near-end splits and dense
  `split-scenes` batches produce valid projects instead of failing validation.
- Showcase fixture provenance is documented and equivalent synthetic media can
  be regenerated with `scripts/generate-showcase-media.sh`.
- Package metadata now reports the exact 72-kind named effect catalog.
- `rustcut --help` now exits successfully and writes usage to stdout; unknown
  commands still exit 2 with usage on stderr.
- The settings gear now uses the same comfortably clickable small-button
  target as the other transport chrome.
- Legacy interface inspector rows now wrap inside the panel, so selecting a
  clip no longer expands the inspector across the preview and timeline.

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
- Project-relative text font files now load/save with the same portability
  rules as media/proxy paths, and portable bundles include media-pool assets,
  custom fonts, and recursively scanned compound-project resources instead of
  silently omitting them
- Portable bundle/unbundle fixed for projects containing text clips with empty
  asset paths; unbundled projects keep portable project-relative resource paths
  and no longer leave duplicate `.bak` project files
- `markers-import --out` now writes the requested file instead of treating the
  flag as a literal output path
- CLI `cut-silence` uses collision-free clip ids, so silence-cutting multiple
  clips in one project no longer creates duplicate timeline objects
- CLI `effect custom FILTER` can add constrained single-graph custom FFmpeg
  filters with injection-prone syntax rejected up front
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
- Exact serde effect/transition/animation/blend/mask catalogs are documented
  and regression-tested, including the non-obvious `hblur` transition spelling
- Manual render-catalog harnesses now sweep the complete
  blend/effect/transition model catalogs instead of stale partial lists, and
  are documented for contributors
- Generated noise-based sound effects now use fixed FFmpeg noise seeds, making
  asset regeneration byte-reproducible
- Optional helper scripts now provide clean `--help`, input/arity/mode/time
  validation instead of argument tracebacks, and fuzz export exits nonzero on
  failure or duration mismatch
- Waveform peak extraction handles `i16::MIN` without overflow
- A/B compare now has the documented `ctrl+b` shortcut instead of an inert
  help-overlay entry
- Preview fitting now invalidates stale measured bounds on resize instead of
  retaining a desktop-sized cover crop in narrow windows
- Caption-import prompts/tooltips now list all supported SRT, WebVTT, and ASS
  formats instead of omitting part of the implemented support
- Narrow media-rail controls now use legible short labels instead of clipped
  full-width captions
- Settings-overlay clicks no longer fall through and close the overlay while
  using its controls
- Legacy research-UI waveform contrast aligned with the total-black theme
- Original procedurally generated confetti Lottie asset replaces the unclear
  third-party LottieFiles example; regeneration script included
- Obsolete GPU `.raw` artifacts and the hard-coded broken probe example removed

## v0.1.0 — first public release (2026-12-14)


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
- 70+ effect kinds (color, LUTs, curves, chroma key, glitch/VHS family,
  fades, motion processing, and audio effects), transitions with handle-aware xfade timing,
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
