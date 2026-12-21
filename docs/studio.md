# Cut Studio manual

Cut Studio is the primary native interface for Cut:

```bash
cargo run --bin studio -- examples/demo/demo.project.json
```

It uses the same UI-agnostic core as the command line and the legacy egui research UI: the versioned project model, validating command engine, undo/redo history, media analysis, compositor, and FFmpeg export pipeline.

The bundled project is cut from real *Matrix* film-trailer footage: the dojo fight, subway hit, helicopter jump, rooftop bullet-time sequence, Neo/Morpheus shots, and closing title. The asset is reproducibly refreshed by:

```bash
python3 scripts/update-matrix-film.py
```

The script downloads the exact Internet Archive trailer copy, verifies its SHA-256, cuts the montage, removes black/promotional flash frames and letterbox bars, and rewrites `examples/demo/matrix-film.mp4`. Provenance and rights notes live in [`examples/demo/CREDITS.md`](../examples/demo/CREDITS.md).

## Interface at a glance

![Cut Studio main window](screenshots/studio-main.webp)

- **Title bar:** new project, undo/redo, save, playback, export format/quality/size/passthrough/platform controls, settings, and Export.
- **Media bin:** file import, Linux/X11 screen recording, caption import/export, thumbnails, durations, waveforms, proxy generation, drag-and-drop import, built-in sounds/stickers, and click-to-insert at the playhead.
- **Preview:** live composited playback through a persistent FFmpeg stream, direct manipulation of the selected layer, composition guides, safe zones, looped ranges, and A/B compare.
- **Transport:** frame navigation, timecode, aspect ratio, track creation, gap closing, split, playback-rate cycling, timeline zoom, canvas size, and frame rate.
- **Timeline:** multitrack editing with filmstrips, waveforms, transition diamonds, keyframe dots, markers, snapping, track controls, horizontal/vertical scrolling, and playback auto-follow.
- **Inspector:** type-aware clip controls. Video clips expose visual controls; audio clips expose audio controls; text clips expose text controls. Controls that cannot apply to the selected clip are hidden instead of silently doing nothing.
- **Status bar:** command results, validation errors, background task state, autosave state, and export progress.

## Total-black design system

Studio uses a true-black canvas rather than a dark-gray theme:

- window, preview, timeline, and empty space sit on `#000000`
- panels are separated by low-contrast charcoal hairlines rather than white slabs
- controls use rounded rectangles and pill shapes
- focus, selection, playhead, snapping, waveform, slider, progress, and primary-action feedback use a restrained phosphor green
- clip types are differentiated by close charcoal luminance steps; user color labels are perceptually dimmed so they do not become bright UI panels
- semantic states retain color only where color carries meaning: errors are red, warnings amber, success green, and informational states cyan
- white is not used as interface chrome; text is light gray and functional color-picker swatches remain colored because they represent media colors

## Responsive layout

The interface is designed to remain usable when the window narrows:

| Width | Layout behavior |
| --- | --- |
| 1100 px and wider | media bin 230 px, inspector 280 px, track headers 190 px |
| 820–1099 px | media bin 170 px, inspector 250 px, track headers 170 px |
| below 820 px | media bin becomes an 80 px rail, inspector 185 px, transport wraps into multiple rows |
| below 900 px | title-bar spacing and labels compact (`vol 100%` → `100%`, `re-encode` → `enc`) while Export remains visible |

The timeline viewport keeps at least 160 px of visible width. Track controls remain visible by tightening their spacing and using compact volume multipliers on narrow rails. Inspector button rows wrap instead of clipping. In the 80 px media rail, long import/record/caption labels collapse to short rail labels while tooltips keep the full action names.

| 900 px | 700 px |
| --- | --- |
| ![Studio at 900 px](screenshots/responsive-900px.webp) | ![Studio at 700 px](screenshots/responsive-700px.webp) |

## Basic editing workflow

1. Open a project or start Studio with a project path.
2. Import media from **Import media…**, by drag-and-drop, or with **record screen**.
3. Click a media-bin item to insert it at the playhead on a compatible track.
4. Drag clips horizontally to move them; drag edges to trim. Snapping uses clip edges, markers, zero, and the playhead.
5. Ctrl+click or marquee-drag to select multiple clips. Grouped clips select and move together.
6. Right-click a clip for split, copy, duplicate, delete, ripple delete, reverse, and enable/disable.

![Clip context menu](screenshots/studio-contextmenu.webp)

Edits pass through the command engine. Invalid operations are rejected with a readable status-bar error instead of corrupting the project. Undo/redo is transactional.

## Preview and playback

Playback uses a persistent FFmpeg raw-video stream of the complete composition: cuts, transitions, overlays, text, masks, effects, and nested compounds follow the same graph used for export. Play/pause suspends and resumes the decoder rather than restarting it. The playhead remains wall-clock accurate even if CPU-only rendering falls behind.

Scrubbing, reverse playback, shuttle playback, and compare mode use a background per-frame path with a bounded cache, so the interface stays responsive. Audio playback renders the project mix in the background and synchronizes it to the playhead; machines without an audio device degrade to video-only playback.

Hovering the timeline while paused skims the composition. Dragging a selected visual clip in the preview moves its transform in canvas pixels.

## Composition guides

Use the **guides** control in the settings overlay (or the `guide` control-channel command) repeatedly to cycle:

1. guides off
2. rule-of-thirds
3. thirds plus center crosshair
4. vertical-platform safe zones

The lines and shaded danger areas use the green accent rather than white overlay chrome.

![Composition guides](screenshots/studio-guides.webp)

## Inspector

![Inspector](screenshots/studio-inspector.webp)

Depending on clip type, the inspector exposes:

- opacity, volume, and pan sliders or steppers
- speed presets and reverse/freeze-frame controls
- fit, fill, flow, and flip controls
- clip color labels and renaming
- transition selection, duration, and removal
- transform, crop, mask, blend-mode, effect, and keyframe controls
- audio fades, normalization, detach-audio, pitch, and audio effects
- motion/face/planar tracking, stabilization, blur-faces, scene split, silence cutting, filler cutting, transcription, uniform-background removal, auto white balance, and auto-reframe
- animation presets such as ken burns, fade, zoom, slide, shake, spin, bounce, typewriter, and rotate

Numeric edits are coalesced into single undo steps where appropriate.

## Text and keyframes

Text clips support live content editing, font size, color, border, shadow, alignment, and style presets. The keyframe editor renders easing-aware curves. Points can be inserted, dragged, deleted, and edited with bezier handles; keyframe diamonds also appear along the bottom edge of timeline clips.

![Text editing and keyframes](screenshots/studio-text-editing.webp)

## Tracks

Track headers provide:

- **M** mute
- **V** visibility on visual tracks
- **D** ducking cycle on audio tracks
- volume cycle on audio tracks
- **L** lock
- up/down track reordering
- duplicate track
- **S** solo

Locking rejects edits on that track. Solo isolates soloed tracks in the audio mix. Visibility affects visual layer collection only.

## Multicam and compounds

Select multiple clips and use the inspector multicam controls to group angles or synchronize them by audio. Number keys cut between grouped angles at the playhead.

Selected clips can also be nested into a compound clip. Compounds render recursively in preview and export and can be opened as nested projects.

## Settings

The settings overlay contains canvas presets for landscape, vertical, square, and social outputs, frame-rate controls, project cover-frame controls, snapping, and guides. The cover can be set at the playhead, returned to automatic, or rendered as a PNG.

![Settings](screenshots/studio-settings.webp)

Canvas presets include 16:9 720p/1080p, 9:16 vertical, 1:1 square, and 4:5 social formats.

## Export

The title bar controls export interactively:

- **format:** mp4, webm, gif, mov, mp3, wav, png
- **quality:** draft, standard, high
- **resolution:** original, 1080p, 720p, 480p
- **passthrough/re-encode:** stream-copy when the project is a pure cut, otherwise re-encode
- **platform:** custom, youtube, tiktok, x, archive

Export runs in the background with stage and percent progress in the status bar. In/out points restrict the exported range. Audio-only formats black out the visual pipeline appropriately; the interactive PNG format renders a full-resolution snapshot at the playhead, while the CLI `frames-export` command writes PNG frame sequences. Marker chapters and optional caption streams are included where the container supports them.

For automation use:

```bash
cargo run --bin rustcut -- export project.json output.mp4 [START END] --aspect 9:16 --size 720x1280
cargo run --bin rustcut -- social-export project.json social-out
cargo run --bin rustcut -- audio-export project.json output.wav
cargo run --bin rustcut -- gpu-export project.json output.mp4 [START END]
```

The full command grammar, including every `edit` operation and interchange
format, is documented in the [command-line reference](cli.md).

## Keyboard shortcuts

| Key | Action |
| --- | --- |
| space | play/pause |
| left/right | step one frame |
| j/k/l | shuttle reverse, pause, forward |
| s | split clip at playhead |
| ctrl+z / ctrl+shift+z | undo/redo |
| ctrl+c / ctrl+v | copy/paste clips at playhead |
| ctrl+d | duplicate selected clip |
| ctrl+left/right | nudge selected clip one frame |
| alt+left/right | slip clip content |
| shift+backspace | ripple delete |
| backspace/delete | delete selection |
| ctrl+a | select all clips |
| escape | close settings/help/menu, then clear selection |
| home/end | timeline start/end |
| up/down | previous/next edit point |
| q/w | ripple trim start/end to playhead |
| ctrl+- / ctrl+= / ctrl+0 | zoom in/out/fit project |
| - / = | zoom out/in without the ctrl modifier |
| ctrl+s / ctrl+o | save/open project |
| ctrl+l | toggle loop playback |
| ctrl+b | toggle original/graded A/B compare |
| i / o / shift+x | mark export in/out/clear range |
| m | add marker |
| ctrl+m / ctrl+shift+m | next/previous marker |
| n | toggle snapping |
| ? | shortcut overlay |
| 1–9 | multicam cut to angle |

The same list is available inside the application through `?`, together with the mouse reference: drag clips to move them, drag empty timeline space for marquee selection, drag clip edges to trim, hover the timeline to skim, drag a selected visual layer in the preview to move its transform, use ctrl+wheel for timeline zoom, use the wheel for horizontal timeline scroll, right-click a clip for its context menu, and double-click a compound clip to edit the nested project.

![Keyboard shortcuts](screenshots/studio-help.webp)

## Automation and verification channel

When Studio is running it listens only on `127.0.0.1:7899` for a line-oriented local control channel. It is not a remote-control surface. Example:

```bash
printf 'scrub 5.2\nselect 5.2\nsplit\nundo\nexport\n' | nc -q 1 127.0.0.1 7899
```

Useful commands include `play`, `pause`, `toggle`, `scrub`, `select`, `split`, `undo`, `redo`, `save`, `zoomfit`, `compare`, `guide`, `settings`, `help`, `contextmenu`, `export`, `copy`, `paste`, `delete`, `transition`, `keyframe`, `effect`, `addtext`, `addtrack`, `markin`, `markout`, `clearrange`, `removebg`, `cover`, `coverclear`, and `captionsexport`. `state` dumps machine-checkable UI/project state to stderr.

The complete accepted verb list is:
`addadj`, `addadjust`, `addmedia`, `addtext`, `addtrack`, `animate`, `aspect`, `beats`, `captions`,
`captionsexport`, `clearrange`, `compare`, `compound`, `contextmenu`, `copy`, `cover`, `coverclear`,
`ctrlselect`, `cutfillers`, `cutsilence`, `delete`, `detach`, `ducktrack`, `dumpkf`, `duplicate`,
`effect`, `export`, `exportfmt`, `exportq`, `faceblur`, `fade`, `fmt`, `fontsize`, `freeze`, `grid`,
`guide`, `help`, `import`, `importurl`, `kenburns`, `keyframe`, `locktrack`, `loop`, `loudness`,
`marker`, `markin`, `markout`, `mccut`, `mcgroup`, `mcsync`, `newproject`, `nextedit`, `nextmarker`,
`normalize`, `nudge`, `open`, `paste`, `pause`, `play`, `poolstate`, `prevedit`, `rate`, `recordscreen`,
`redo`, `reframe`, `removebg`, `reverse`, `rippledelete`, `rippletrimend`, `rippletrimstart`, `save`,
`scenes`, `scroll`, `scrub`, `select`, `setprop`, `settext`, `settings`, `slip`, `snaptoggle`, `social`,
`speed`, `split`, `state`, `toggle`, `track`, `trackface`, `trackplanar`, `transition`, `trd`, `trim`,
`tts`, `undo`, `whitebalance`, `words`, `zoomfit`, `zoomin`, `zoomout`

This interface exists so interactive behavior can be smoke-tested end-to-end in a virtual display without relying on pixel-perfect synthetic input.

See also the [CapCut feature audit](capcut-feature-audit.md) for the current parity matrix.

## Optional transcription and speech tools

Studio caption transcription and filler-word cutting use the Python `faster-whisper` package through `scripts/transcribe.py` and `scripts/fillers.py`. From the repository root install the optional dependencies with:

```bash
python3 -m pip install -r requirements.txt
```

The tiny model is used interactively for transcription. Filler detection honors `WHISPER_MODEL` (for example `base` or `small`). `RUSTCUT_TRANSCRIBE` can point to a compatible script. Text-to-speech in Studio uses FFmpeg's local flite voice and writes the generated WAV beside the project when possible.

Caption file import is non-destructive: it creates a fresh text track and resolves overlapping cue timings deterministically instead of corrupting the timeline. In Studio the batch is one undoable operation; the CLI writes the normalized caption track directly to the project file.

## Recovery and media safety

- Projects save atomically.
- Edits autosave to `<project>.autosave.json` after a short dirty interval.
- Opening a project with a newer autosave recovers it transparently.
- Missing media appears as an offline placeholder; relinking one missing path repairs every clip using it.
- Proxies are used for preview decode only; export always uses original media.
- Render caches are disposable and are not part of the project format.
