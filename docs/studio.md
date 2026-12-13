# Rustcut Studio — gpui-kit interface

`rustcut-studio` is the native gpui-kit UI for the rustcut editor core
(`cargo run --bin studio -- path/to/project.json`). It shares the full
UI-agnostic core with the egui UI: project model, command engine with
undo/redo and validation, FFmpeg render pipeline, compositor.

## Panels

- **Media bin** — import media through the native file dialog; clicking an
  item adds it at the playhead on a matching track (validated: overlaps
  are rejected with a readable error in the status bar).
- **Preview** — live composited frame at the playhead, rendered in a
  background thread so the interface never freezes. Playback is
  wall-clock accurate: the playhead tracks real time even when frame
  rendering is slower than realtime on CPU-only machines. The panel
  sizes itself to the window and letterboxes any canvas aspect.
- **Audio playback** — on play, the project's full audio mix (all
  tracks, volume/pan/keyframe automation) renders to a temp wav in the
  background and plays in sync from the playhead offset; the mix is
  rebuilt after any edit. Machines without an audio device degrade
  silently to video-only.
- **Inspector** — per-clip editing:
  - opacity/volume sliders (coalesced into single undo steps)
  - speed presets 0.5x/1x/2x/4x
  - transitions: picker with all 41 kinds, current transition with
    remove button
  - keyframes: diamond toggle per animatable property at the playhead
    (opacity, scale, position_x/y, rotation); points render as cyan
    diamonds along the clip's bottom edge
  - transform steppers (x/y/scale/rotation)
  - blend mode cycler (14 modes)
  - crop steppers
  - effects: list with remove buttons + scrollable picker of 28 video
    effects
  - masks: one-click rectangle/ellipse/linear mask add/remove
  - text input for text clips, applied live through the command engine
- **Timeline** — colored clips per asset type, white selection border,
  drag to move, drag edges to trim, snapping to playhead/edges/zero,
  zoom (-/+ in transport, ctrl±), horizontal scrolling with playback
  auto-follow, vertical scroll for many tracks, transition diamonds,
  keyframe diamonds, audio waveforms, markers on the ruler.
- **Track headers** — per-track mute (M) and visibility (V) toggles.
- **Multi-select** — ctrl+click toggles clips in the selection set;
  delete/copy/paste/drag operate on the whole group, paste preserves
  relative timing across tracks.
- **Context menu** — right-click any clip: split/copy/duplicate/
  delete/ripple-delete/reverse/enable-disable at the cursor.
- **Editing proxies** — imported video above 1280px wide gets a
  lightweight 640px proxy transcoded in the background (content-keyed
  cache); preview decode uses it, export always uses the original.
- **Autosave + crash recovery** — edits mark the project dirty; five
  seconds later it is written to `<project>.autosave.json` (at most every
  10s). Opening a project with a newer autosave transparently recovers it,
  iMovie-style.
- **Skimming** — hovering the timeline while paused moves the playhead
  under the cursor, iMovie-style, on top of the filmstrip thumbnails.
- **Audio fade handles** — one-click in/out/both/clear buttons in the
  inspector write volume keyframe envelopes (undoable as one step).
- **Chroma key** — green/blue-screen keying with similarity/blend/spill
  controls, compositing verified pixel-exact against manual ffmpeg chains.
- **Animation presets** — one-click ken burns (iMovie-style slow
  zoom+drift), fade/zoom/slide/rotate/spin/bounce/shake, synthesized
  into ordinary editable keyframes.
- **Filmstrip thumbnails** — video clips render per-second frame
  strips (trim/speed-aware, disk-cached per media), the media bin shows
  poster frames — the iMovie/CapCut visual language.
- **Media pool** — imported media lives in the project bin independent
  of timeline use (persists in the project file); click a bin entry to
  add it at the playhead. Imports never force timeline placement.
- **Playback rate** — transport cycler 0.5x/1x/1.5x/2x applies to both
  playhead clock and audio pitch-compensated speed.
- **Export controls** — title bar cycles format (mp4/webm/gif/mov),
  quality (draft/std/high → crf+preset) and resolution (orig/1080p/
  720p/480p aspect-preserved).
- **Track headers** — mute (M), visibility (V), lock (L — edits on the
  track are rejected), solo (S — audio mix isolates soloed tracks).
- **Captions** — import .srt/.vtt from the media bin; every caption
  becomes a timed text clip on a fresh text track.
- **Direct manipulation** — dragging in the preview canvas moves the
  selected clip's transform in canvas pixels.
- **Effects** — the inspector picker follows the clip type: 28 video
  effects for video/image/text, 21 audio effects for audio clips; every
  numeric parameter gets steppers that coalesce into single undo steps.
- **Title bar** — undo/redo/save/play, export format cycler
  (mp4/webm/gif/mov) and export button with live stage+percent progress
  in the status bar.

## Keyboard

| key | action |
| --- | --- |
| space | play/pause |
| left/right | step one frame |
| s | split clip at playhead |
| ctrl+z / ctrl+shift+z | undo/redo |
| ctrl+c / ctrl+v | copy/paste clip(s) at playhead — multi-clip copies keep relative timing across tracks |
| ctrl+d | duplicate clip into the first free slot after it |
| ctrl+left/right | nudge selected clip one frame |
| ctrl+m / ctrl+shift+m | jump to next/previous marker |
| home / end | jump to timeline start / end |
| ctrl+a | select all clips |
| escape | close context menu, then clear selection |
| backspace | delete selected clip |
| shift+backspace | ripple delete |
| ctrl+- / ctrl+= | timeline zoom |
| ctrl+s / ctrl+o | save / open project |
| m | add marker at playhead |

The transport bar also exposes: add video/audio track, close gap at
playhead, split — mirroring the keyboard-driven workflow for mouse
users.

## Verification harness

Mouse input cannot be injected into the nested-weston development
environment, so the studio exposes a debug control channel on
`127.0.0.1:7899` — one command per line:
`play pause toggle scrub T split undo redo save export exportfmt FMT
zoomin zoomout scroll PX select T ctrlselect T trim START END copy paste
rippledelete delete transition KIND keyframe PROP marker state addtrack
reverse closegap addtext captions PATH effect KIND duplicate nudge F
nextmarker`

Every editing interaction above was verified end-to-end through this
channel against the same code paths the input handlers use.
