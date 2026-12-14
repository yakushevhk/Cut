# Alternative editors — feature research

What peer open-source editors do, what Cut already matches, and what we
adopted or still owe. Surveyed December 2026.

## OpenCut (OpenCut-app/OpenCut, MIT)

CapCut-inspired editor for web/desktop/mobile. Currently being rewritten
with a **Rust core** — validating this project's architecture choice.
Their roadmap items: plugin-first architecture, MCP server for AI agents,
headless/batch rendering, in-editor scripting tab.

- Cut already exceeds the classic web version's editing depth (keyframes,
  masks, tracking, multicam, compound clips, interchange formats).
- Adopted ideas: none pending — their plugin/headless directions map to
  Cut's existing CLI; plugin architecture noted as a possible future.

## LosslessCut (mifi/lossless-cut, GPL)

The reference for speed: lossless stream-copy cutting, remuxing, track
extraction, chapter/marker import-export, black/scene/silence detection.

- Cut matches: scene split, silence cut, marker/EDL/CSV import-export,
  audio-only export, frame snapshots.
- Gap adopted to roadmap: **stream-copy passthrough export** for pure-cut
  timelines (no effects/transitions/transforms) — export in seconds
  instead of re-encoding. Accuracy caveat: stream-copy cutting is
  keyframe-quantized unless paired with smart-rendering of partial GOPs.

## Shotcut (mltframework/shotcut, GPL)

Mature FFmpeg-based editor. Notable features beyond Cut's set:

- **webcam/audio capture directly into the editor** — adopted: screen
  recording landed as a studio feature (see below)
- network stream playback (HTTP/HLS/RTMP) — shipped (see table below)
- Lottie animation import — shipped; Rive remains unadopted (no mature
  Rust runtime)
- ASS/SSA subtitle import — shipped alongside SRT/VTT

## Kdenlive (KDE/kdenlive, GPL)

Timeline preview rendering (pre-rendering sections for smooth playback),
proxy editing, subtitling, effects library.

- Cut matches proxies and segment-cached preview; timeline pre-rendering
  is effectively covered by the export segment cache shared with preview.

## Olive (olive-editor/olive, GPL)

Node-based compositing — powerful but a different paradigm. Not adopted:
Cut's layered track model is deliberate (CapCut/iMovie convention).

## Adopted into Cut from this research

| Feature | Inspired by | Status |
| --- | --- | --- |
| zoom-to-fit timeline (ctrl+0) | Premiere/Kdenlive convention | shipped |
| screen recording into media bin | Shotcut capture panel | shipped |
| stream-copy passthrough export | LosslessCut | shipped |
| network stream import (http/rtsp/rtmp) | Shotcut | shipped |
| lottie vector animation clips | Shotcut/lottie-web ecosystem | shipped |

## Permanent non-goals (unchanged)

Anything requiring copying proprietary CapCut implementation, telemetry,
accounts, or server interoperability.
