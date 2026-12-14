# Changelog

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
- 70+ effects (color, LUTs, curves, chroma key, glitch/VHS family,
  23 audio effects), transitions with handle-aware xfade timing,
  10 mask shapes with keyframed feathering/inversion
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
