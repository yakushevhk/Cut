# Cut Studio — gpui-kit interface

`rustcut-studio` is the native gpui-kit UI for the rustcut editor core
(`cargo run --bin studio -- path/to/project.json`). It shares the full
UI-agnostic core with the egui UI: project model, command engine with
undo/redo and validation, FFmpeg render pipeline, compositor.

## Responsive layout

The interface adapts when the window narrows:

- **below 1100px** the media bin shrinks from 230px to a 170px rail
- **below 820px** it collapses further to 120px
- the transport bar wraps onto multiple rows instead of pushing the
  inspector offscreen
- the timeline viewport always keeps at least 160px of visible width
- the center column is allowed to shrink below its content width, so the
  inspector never gets pushed offscreen; at 700px the transport wraps
  into four compact rows with every control still reachable

![responsive at 700px](screenshots/responsive-700px.webp)

![responsive at 900px](screenshots/responsive-900px.webp)


## Design system

The interface is monochrome by design: every control surface sits on a
neutral gray ramp (panel backgrounds step from 5.5% to 16% lightness,
text at 52%/92%), and accent, focus, selection and primary actions are
all white-on-dark steps of brightness rather than hue. The video itself
is the only color in the application — the professional-editor
convention of keeping the viewer's pixels uncontaminated by chrome.
Clip types on the timeline differentiate by lightness rather than color;
user color labels collapse to perceptual luminance. Semantic colors that
carry meaning (error states) remain the one exception.

## Panels

- **Media bin** — import media through the native file dialog; clicking an
  item adds it at the playhead on a matching track (validated: overlaps
  are rejected with a readable error in the status bar).
- **Preview** — playback runs through a persistent ffmpeg stream that
  decodes the full composition continuously (transitions, overlays, text
  — the same graph export uses), reaching realtime cadence on ordinary
  projects. Scrubbing, reverse shuttle and compare view fall back to
  per-frame rendering in a background thread, so the interface never
  freezes either way. Play/pause suspends and resumes the decoder
  instead of restarting it. Playback is wall-clock accurate: the
  playhead tracks real time even when frame rendering is slower than
  realtime on CPU-only machines. The panel sizes itself to the window
  and letterboxes any canvas aspect.
- **Audio playback** — on play, the project's full audio mix (all
  tracks, volume/pan/keyframe automation) renders to a temp wav in the
  background and plays in sync from the playhead offset; the mix is
  rebuilt after any edit. Machines without an audio device degrade
  silently to video-only.
- **Inspector type gating** — the inspector follows the clip type: audio
  clips never show pixel-only controls (opacity, transform/blend/crop,
  masks, visual transitions, motion/face/planar tracking, animation
  presets), and their keyframeable properties reduce to volume/pan/speed.
  Controls that do nothing are hidden rather than silently inert.
- **New project safety** — clicking New with unsaved changes asks for a
  confirming second click within three seconds; a single stray click can
  never discard the edit.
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
- **Multi-select** — ctrl+click toggles clips in the selection set, or
  drag a rubber band across the timeline to marquee-select every clip
  the rectangle touches across rows (the drag must pass over clips —
  pure empty-area drags hit a gpui hit-testing limitation);
  delete/copy/paste/drag operate on the whole group, paste preserves
  relative timing across tracks.
  While dragging, a cyan line marks the edge/marker/playhead the clip is
  snapped to.
- **Clip grouping** — select multiple clips and press group in the
  inspector; clicking any member then selects the whole group
  (CapCut/Premiere behavior). ungroup releases them. Multicam angle
  groups use the same mechanism internally.
- **Context menu** — right-click any clip: split/copy/duplicate/
  delete/ripple-delete/reverse/enable-disable at the cursor.
- **Editing proxies** — imported video above 1280px wide gets a
  lightweight 640px proxy transcoded in the background (content-keyed
  cache); preview decode uses it, export always uses the original.
- **Offline media + relink** — clips whose source files were moved or
  deleted render as red placeholders labelled «(offline)» in the
  timeline, with a status-bar count on project open. The inspector
  offers a relink action to point the clip at the file's new location;
  every clip referencing the same path is repaired at once.
  ![offline media](screenshots/studio-offline-media.webp)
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
  zoom+drift), fade/zoom/slide/rotate/spin/bounce/shake/typewriter/
  fade-up, synthesized into ordinary editable keyframes. Typewriter
  reveals text left-to-right through an anchored rectangle mask
  (widening mask.width keyframes) — verified pixel-exact in export:
  hidden at the start, half-revealed mid-animation, full at the end.
- **Filmstrip thumbnails** — video clips render per-second frame
  strips (trim/speed-aware, disk-cached per media), the media bin shows
  poster frames — the iMovie/CapCut visual language.
- **Media pool** — imported media lives in the project bin independent
  of timeline use (persists in the project file); click a bin entry to
  add it at the playhead. Imports never force timeline placement.
- **Playback rate** — transport cycler 0.5x/1x/1.5x/2x applies to both
  playhead clock and audio pitch-compensated speed.
- **Export controls** — title bar cycles format (mp4/webm/gif/mov/mp3/wav/png),
  quality (draft/std/high → crf+preset) and resolution (orig/1080p/
  720p/480p aspect-preserved).
- **Track headers** — mute (M), visibility (V), lock (L — edits on the
  track are rejected), solo (S — audio mix isolates soloed tracks).
- **Captions** — import .srt/.vtt from the media bin; every caption
  becomes a timed text clip on a fresh text track.
- **Direct manipulation** — dragging in the preview canvas moves the
  selected clip's transform in canvas pixels.
- **Effects** — the inspector picker follows the clip type: 45 video
  effects for video/image/text, 24 audio effects for audio clips; every
  numeric parameter gets steppers that coalesce into single undo steps.
- **Title bar** — undo/redo/save/play, export format cycler
  (mp4/webm/gif/mov/mp3/wav/png) and export button with live stage+percent progress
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
| ctrl+- / ctrl+= / ctrl+0 | timeline zoom in / out / fit project |
| ctrl+s / ctrl+o | save / open project |
| m | add marker at playhead |
| i / o / shift+x | export range in/out/clear |
| j / k / l | shuttle reverse/pause/forward |
| q / w | ripple trim clip start/end to playhead |
| up / down | jump to previous/next edit point |
| n | toggle snapping |
| - / = | timeline zoom |
| ? | keyboard shortcut cheat sheet overlay |
| 1-9 | multicam: cut to angle n at playhead |
| ctrl+l | toggle playback loop |
| alt+left/right | slip edit selected clip |

The transport bar also exposes: add video/audio track, close gap at
playhead, split — mirroring the keyboard-driven workflow for mouse
users.


## AI tools (inspector, per selected clip)

- **transcribe** — ffmpeg extracts the clip's used audio range,
  faster-whisper transcribes it in the background (tiny model, CPU), and
  the segments land as timed text clips exactly under the clip. One undo
  step removes the whole operation.
- **words** — karaoke-style word-by-word captions using whisper's
  word-level timestamps; every word becomes its own clip with a pop-in
  scale animation.
- **tts** — speaks the text of a selected text clip (flite) onto a new
  audio track aligned beneath it.
- **track motion** — template tracking of the main video: for the main
  clip it inverts into stabilization, for overlays it pins them to the
  background motion.
- **track face** — frontal-face detection tracked per frame; transform
  keyframes follow the face.
- **track planar** — multi-point surface tracking writing corner-pin
  keyframes, pinning overlays to moving planes (screens, signs).
- **blur faces** — one click: a duplicate overlay with an elliptical
  feathered mask + pixelation whose mask keyframes follow detected faces.
- **normalize** — measures loudness and sets clip gain to -14 LUFS.
- **silence cut** — detects silent ranges and ripple-deletes them.
- **beat / scene detection** — drops markers on audio beats or visual
  scene cuts; markers participate in snapping.

## Multicam

Select the angle clips on separate tracks, press multicam — they group
into an angle set. sync audio cross-correlates the angles' waveforms and
shifts them into alignment (sample-accurate). During playback, keys 1-9
cut all angles at the playhead and switch enablement from the cut point.

## Compound clips (nested sequences)

Select clips, press compound — they move into a nested project file and
are replaced by one reference clip. Double-click the compound clip to
edit inside it; ctrl+o returns. Export pre-renders nesting recursively
(up to 6 levels); preview and filmstrips render inside compounds through
an mtime-keyed cache render.

## Speed and time

- speed presets 0.5x/1x/2x/4x plus speed keyframes (velocity ramping)
  evaluated through exact keyframe-integration in both pipelines
- reverse, freeze frame, optical-flow interpolation buttons
- tape-pitch mode: with pitch correction off, audio repitches like tape
  (440Hz becomes exactly 880Hz at 2x)

## Composition guides and canvas presets

The settings overlay (gear) switches canvas aspect between 16:9, 9:16
vertical, 1:1 and 4:5 social formats, frame rate, snapping and guides.
Guides overlay thirds, center cross and vertical-platform safe zones
(TikTok/Reels UI margins) on the preview.

![Rule-of-thirds guides over the preview](screenshots/studio-guides.webp)

Switching to the 9:16 vertical preset letterboxes landscape content
inside the vertical canvas until clips are reframed or set to fill:

![Vertical 9:16 canvas preset](screenshots/studio-vertical-canvas.webp)

## Media bin libraries

Beyond imports: 10 procedurally synthesized SFX (whoosh/pop/ding/riser…)
and 8 stickers (star/heart/arrow…) — license-clean, generated by scripts
in the repo. Clicking inserts at the playhead on a matching track.

## Color and image

- 49 video effects in the picker including color grading, blurs, glow,
  sharpen, noise, vignette, chroma key
- auto white balance: gray-world analysis of the frame at the playhead
- ken burns presets: live pan/zoom keyframes on still images
- grid arrangement: selected clips lay out as a video wall collage
- social hook template: HOOK/VALUE/CTA three-beat vertical opener

## Verification harness

Keyboard input cannot be injected into the nested-weston development
environment (no virtual-keyboard protocol — mouse clicks work through
xdotool once the weston window is raised), so the studio exposes a debug
control channel on
`127.0.0.1:7899` — one command per line:
the full set (94 commands), grouped:

- transport: `play pause toggle rate R loop scrub T scroll PX`
- editing: `split copy paste delete rippledelete undo redo trim START
  END rippletrimstart rippletrimend slip F nudge F duplicate reverse
  freeze detach compound cutsilence cutfillers`
- selection/navigation: `select T ctrlselect T nextedit prevedit
  nextmarker snaptoggle zoomin zoomout zoomfit`
- clip properties: `setprop K V speed X transition KIND keyframe PROP
  dumpkf effect KIND fade IN OUT animate PRESET kenburns loudness
  normalize whitebalance`
- tracks/markers: `addtrack KIND addadj addadjust locktrack ducktrack
  marker markin markout clearrange`
- AI/analysis: `track trackface trackplanar faceblur scenes beats
  captions PATH words tts reframe`
- project/export: `newproject open PATH save import PATH importurl URL
  addmedia PATH addtext captions export exportfmt FMT exportq fmt FMT
  aspect RATIO recordscreen`
- inspection: `state poolstate contextmenu settings help guide compare
  grid social fontsize N settext TXT mccut N mcgroup mcsync trd`

`state` dumps machine-checkable ground truth (playhead, selection,
clips, tracks) to the log — pixels can lie on a frozen compositor, but
state cannot.

Every editing interaction above was verified end-to-end through this
channel against the same code paths the input handlers use.

## Adjustment layers

`+adj` in the transport (or the `addadjust` control command) drops a generated
clip on the topmost free visual track at the playhead. Effects added to it in
the inspector apply to everything composited beneath it — the CapCut
adjustment-layer workflow. Verified end-to-end: a full-timeline blur
adjustment drops exported edge density from 0.0183 to 0.0001.

## Export range (in/out points)

`i` marks the export in-point at the playhead, `o` the out-point (rejected if
it would invert the range), `shift-x` clears. The export honors the range
frame-exactly — a 2s→5s range exports exactly 3.000s. Control commands:
`markin` / `markout` / `clearrange`. Loading or creating a project clears
stale ranges.

## Audio-only export

Exporting to `wav` / `mp3` / `m4a` / `ogg` / `flac` bypasses the video
pipeline entirely and renders the project mix straight into the audio
container (pcm_s16le / libmp3lame / aac / vorbis / flac), honoring range,
solo/mute and all clip audio processing. The format button in the transport
cycles mp4 → webm → gif → mov → mp3 → wav → png.

## Drag-and-drop import

Media files dragged from the OS file manager onto the media bin import
straight into the pool — alongside the file-picker button.

## Screen recording

The media bin's **record screen** button captures the full screen with the
cursor burned in (ffmpeg x11grab, 30 fps, ultrafast x264 into Matroska).
Click again to stop — the finished clip imports straight into the media bin,
ready to drop on the timeline for cropping, zooming into regions, splitting
and the rest of the standard edit flow. Stopping sends SIGINT so ffmpeg
finalizes the container cleanly; a hard kill would lose the buffered stream.
The capture target display comes from `CAPTURE_DISPLAY`/`DISPLAY`.

## Stream-copy passthrough export

LosslessCut-style fast path: the settings bar's **re-encode/passthrough**
toggle switches export into stream-copy mode. When the project is a single
untouched clip — no effects, transforms, crop, transitions, or extra tracks —
the encoded streams are copied instead of re-encoded, so export is near
instant and generation-lossless. Cutting follows keyframe accuracy (ffmpeg
seeks to the nearest keyframe before the cut point); anything beyond a plain
trim silently falls back to the full re-encode pipeline. Export ranges
disable passthrough.

## Keyframe editor

Every keyframe track on the selected clip lists in the inspector with a
visual curve strip: the easing-aware envelope rendered through the same
evaluator the export pipeline uses, with a dot per keyframe point and
quarter-value gridlines. Click anywhere on the curve to scrub the playhead
to that time — or grab a point dot and drag it: horizontal moves retime
the keyframe, vertical moves revalue it, all coalesced into a single undo
step and re-rendered live. Below it the points row: click a time to jump exactly onto
the point (the property editors then show its value), cycle per-point
easing (lin/in/out/io/bez/hold), delete points individually. Tracks vanish
when their last point goes. Previously keyframes were effectively
write-only — created at the playhead but impossible to inspect or adjust.

Points eased `bez` expose draggable bezier control handles on the strip —
orange dots tied to the segment endpoints by tangent lines, like CapCut's
curve editor. Dragging a handle reshapes the segment live through the same
cubic-bezier evaluator the export uses; handles that overshoot the strip
pin to its edge and stay grabbable there, and handle drags coalesce into
the same single undo step as point drags.

![keyframe editor](screenshots/studio-keyframe-editor.webp)

## Filler-word cutting

Talking-head cleanup: the inspector's **cut fillers** transcribes the clip
with faster-whisper word timestamps, finds the filler words (um/uh/erm/hmm
plus эм/эээ/мм), cuts them and ripples the timeline closed in one undoable
step — the same segmenting machinery as cut silence with a transcription
detector. Accuracy depends on the whisper tiny model hearing fillers as
fillers; clean close-mic speech works best. Control channel: `cutfillers`.

## Chapter markers in export

Timeline markers are muxed into exported mp4/mov/mkv as container chapters —
YouTube turns them into seek-bar chapter navigation automatically. A chapter
spans from its marker to the next one; content before the first marker gets
a generic "start" chapter so early sections are never mislabeled.

## Platform export presets

The settings bar's **custom/youtube/tiktok/x/archive** cycle tunes the
encode for the destination: youtube gets 1080p floor at crf18/slow (their
recompression rewards clean input), tiktok/reels vertical 1080×1920,
x/twitter a resilient 720p crf24, archive crf14/slow. An explicit size
selection in the settings bar still wins over the preset.

## A/B compare view

The transport bar's **A/B** toggle turns the preview into a before/after
split: left half renders the project with every effect and adjustment
layer stripped, right half renders the full grade — one white divider
baked between them. Standard colorist workflow for judging whether a
treatment actually improves the picture. Control channel: `compare`

![A/B compare view](screenshots/studio-compare.webp).

## Auto-reframe

CapCut-style vertical conversion: the inspector's **auto reframe** button
(on a video clip, vertical/square canvases) analyzes motion frame-by-frame,
finds the action's horizontal center, and writes animated `crop.left` /
`crop.right` keyframes that keep the action centered in the narrower
canvas — no manual keyframing. Positions are exponentially smoothed so
noise never yanks the window, static frames hold the last position, and the
window clamps inside the frame edges instead of showing black. Control
channel: `reframe` with a clip selected.

## Lottie animations

Lottie vector animations (`.json` in the format lottie-web popularized)
import straight into the media pool and drop onto the timeline like any
clip. At render time rlottie rasterizes the animation frame-by-frame into a
lossless qtrle intermediate with alpha — cached by content hash — so the
whole pipeline (seeking, scaling, overlay compositing, transitions, export)
treats it as ordinary video. Small animations rasterize at 2x so they stay
crisp on large canvases.

![Lottie overlay composited over footage](screenshots/lottie-export.webp)

## Network stream import

Media pool imports accept network URLs (`http(s)://`, `rtsp://`, `rtmp://`) —
ffprobe/ffmpeg read them natively, so a stream can be edited like a local
file. Automation: `importurl <url>` on the control channel.

## Export destination

The export button opens the platform save dialog (defaulting to the project
directory). The control channel uses the headless temp path so automation
never hits a dialog.

## Rotated text and overlay transparency

Overlay text clips with rotation (static or keyframed) render through the
standard layer compositing chain — rasterized onto a transparent canvas,
then rotated/scaled/positioned like any other layer — so export and live
preview match. Rotated video/image overlays composite with correct
transparent corners (alpha is materialized before the rotate filter;
without it the corners decode as opaque black boxes).

`setprop` in the control channel writes the keyframe value when a keyframe
exists at the playhead, and falls back to the static property otherwise —
`setprop transform.rotation_degrees 25` on an unkeyframed clip just rotates
it. Transform keyframes animate rotation per-frame in both pipelines.

![Rotated title in the live preview](screenshots/studio-rotated-text.webp)
