# Cut Studio manual

Cut Studio is the primary editing interface:

```bash
cargo run --bin studio -- examples/demo/demo.project.json
```

It shares one core with the CLI and the legacy research UI: the versioned project model, validating command engine, undo/redo history, media analysis, compositor, and FFmpeg export pipeline. An edit made in Studio is the same operation the CLI can perform, validate, and undo.

The bundled demo project is cut from real *Matrix* film-trailer footage — the dojo fight, the rooftop bullet-time sequence, Neo and Morpheus shots, and the closing title. It can be regenerated with `python3 scripts/update-matrix-film.py`; provenance and rights notes live in [`examples/demo/CREDITS.md`](../examples/demo/CREDITS.md).

## Interface tour

![Cut Studio main window](screenshots/studio-main.webp)

| Area | What it does |
| --- | --- |
| **Title bar** | Project identity, New/Open/Save, undo/redo, help, settings, and the primary Export action |
| **Media bin** | Import files or drag-and-drop, screen recording, captions import/export, thumbnails, waveforms, proxies, built-in sounds and stickers — click to insert at the playhead |
| **Preview** | Live composited playback, direct layer dragging, composition guides, looped ranges, A/B compare |
| **Transport** | Centered playback controls, timecode, playback rate, looping, composition guides, and A/B compare |
| **Timeline** | Editing toolbar plus multitrack lanes with filmstrips, waveforms, transition diamonds, keyframe dots, markers, snapping, zoom, and aspect controls |
| **Inspector** | Type-aware clip controls — video, audio, and text clips each expose only the controls that apply to them |
| **Status bar** | Command results, validation errors, background tasks, autosave and export progress |

## Editing workflow

1. Open a project, or start Studio with a project path.
2. Import media with **Import media…** or by dropping files onto the media bin.
3. Click a media-bin item to insert it at the playhead.
4. Drag clips to move them; drag clip edges to trim. Clips snap to edges, markers, zero, and the playhead.
5. Ctrl+click or marquee-drag for multi-selection. Grouped clips move together.
6. Right-click a clip for split, copy, duplicate, delete, ripple delete, reverse, and enable/disable.

![Clip context menu](screenshots/studio-contextmenu.webp)

Every edit passes through the command engine: invalid operations are rejected with a readable status-bar error instead of corrupting the project, and undo/redo is transactional.

## Preview and playback

Playback uses a persistent FFmpeg raw-video stream of the full composition — cuts, transitions, overlays, text, masks, effects, and nested compounds follow the same graph used for export. Pausing suspends the decoder instead of restarting it, and the playhead stays wall-clock accurate even when CPU rendering falls behind. Audio plays from a background-rendered project mix synchronized to the playhead; machines without an audio device degrade to video-only playback. When a project has a saved cover frame, Studio opens at that representative frame; blank projects start at zero. Measured startup, playback, scrubbing, memory, and export characteristics are documented in [Benchmarks](benchmarks.md).

Useful preview behaviors:

- hovering the timeline while paused skims the composition
- dragging a selected visual clip in the preview moves its transform in canvas pixels
- **ctrl+b** toggles A/B compare against the ungraded original
- composition guides cycle through off → rule-of-thirds → thirds+center → vertical safe zones

![Composition guides](screenshots/studio-guides.webp)

## The inspector

![Inspector](screenshots/studio-inspector.webp)

The inspector follows the selected clip and groups controls into Clip, Appearance & Mix, Timing, Clip State, AI Tools, Transitions, Animation, Transform, and Effects sections. Transition and effect browsers stay collapsed until needed, so the common controls remain readable. Depending on clip type it exposes:

- opacity, volume, and pan; speed presets with reverse, freeze, and pitch control
- fit, fill, flow, and flip modes; clip color labels and renaming
- transitions — selection, duration, alignment, removal
- transform, crop, masks, blend modes, effects, and keyframes
- audio fades, normalization, detach-audio, and audio effects
- motion/face/planar tracking, stabilization, face blur, scene split, silence and filler cutting, transcription, background removal, auto white balance, auto-reframe
- animation presets: ken burns, fade, zoom, slide, shake, spin, bounce, typewriter, rotate

Numeric edits coalesce into single undo steps where appropriate.

## Text and keyframes

Text clips support live content editing, font size, color, border, shadow, alignment, and style presets. The keyframe editor renders easing-aware curves: points can be inserted, dragged, deleted, and shaped with bezier handles, and keyframe diamonds appear along the bottom edge of timeline clips.

![Text editing and keyframes](screenshots/studio-text-editing.webp)

## Tracks and multicam

Track headers keep the everyday controls visible — mute, visibility, volume on audio tracks, and lock. The per-track **⋯** menu holds solo, ducking, reordering, and duplication. Locking rejects edits on that track; solo isolates tracks in the audio mix.

Selected clips can be grouped as multicam angles — synchronized by audio and cut with number keys — or nested into compound clips that render recursively and open as nested projects.

## Settings and project cover

The settings overlay holds canvas presets (16:9 720p/1080p, 9:16 vertical, 1:1 square, 4:5 social), frame-rate controls, project cover-frame controls, snapping, and guides. The cover can be set at the playhead, returned to automatic, or rendered as a PNG.

![Settings](screenshots/studio-settings.webp)

## Responsive layout

The interface stays usable as the window narrows. Side panels shrink first, the media bin collapses to an 80 px rail, timeline and inspector rows wrap instead of clipping, and nonessential title-bar labels drop out.

| 900 px | 700 px |
| --- | --- |
| ![Studio at 900 px](screenshots/responsive-900px.webp) | ![Studio at 700 px](screenshots/responsive-700px.webp) |

| Width | Layout |
| --- | --- |
| 1100 px and wider | media bin 230 px, inspector 280 px, track headers 190 px |
| 820–1099 px | media bin 170 px, inspector 250 px |
| below 820 px | media bin 80 px rail, inspector 185 px, compact title-bar labels |

## Export

The **Export** button opens a focused export dialog: format (mp4, webm, gif, mov, mp3, wav, png), quality, resolution, passthrough/re-encode, platform preset (custom, youtube, tiktok, x, archive), range, and master volume. The dialog only shows controls relevant to the selected container: audio exports keep bitrate-quality, range, and volume; still PNG export stays minimal; video exports keep resolution/platform controls. GIF export uses a two-pass palette pipeline through the same cancellable Studio export path. Export runs in the background with progress and cancellation in the status bar. In/out points restrict the range; marker chapters and caption streams embed where the container supports them. Empty timelines explain what is missing and disable the export action instead of failing after the file picker.

![Export dialog](screenshots/studio-export.webp)

For automation:

```bash
cargo run --bin rustcut -- export project.json output.mp4 [START END] --aspect 9:16 --size 720x1280
cargo run --bin rustcut -- social-export project.json social-out
cargo run --bin rustcut -- audio-export project.json output.wav
```

The full command grammar is in the [command-line reference](cli.md).

## Keyboard shortcuts

| Key | Action |
| --- | --- |
| space | play / pause |
| j / k / l | shuttle reverse / pause / forward |
| left / right | step one frame |
| home / end | timeline start / end |
| up / down | previous / next edit point |
| s | split clip at playhead |
| q / w | ripple trim start / end to playhead |
| ctrl+z / ctrl+shift+z | undo / redo |
| ctrl+c / ctrl+v | copy / paste clip |
| ctrl+d | duplicate clip |
| delete / shift+backspace | delete / ripple delete |
| ctrl+arrows / alt+arrows | nudge one frame / slip content |
| ctrl+a | select all clips |
| ctrl+- / ctrl+= / ctrl+0 | zoom in / out / fit |
| ctrl+s / ctrl+o | save / open project |
| ctrl+l | loop playback |
| ctrl+b | A/B compare original vs graded |
| i / o / shift+x | mark export in / out / clear |
| m / ctrl+m | add marker / jump to marker |
| n | toggle snapping |
| 1–9 | multicam cut to angle |
| ? | shortcut overlay |
| escape | close overlay, then clear selection |

The same list is available inside the application through `?`, together with the mouse reference.

![Keyboard shortcuts](screenshots/studio-help.webp)

## Optional transcription and speech tools

Caption transcription and filler-word cutting use the Python `faster-whisper` package through `scripts/transcribe.py` and `scripts/fillers.py`:

```bash
python3 -m pip install -r requirements.txt
```

The tiny model is the interactive default; filler detection honors `WHISPER_MODEL` (`base` or `small`). `RUSTCUT_TRANSCRIBE` can point to a compatible script. Text-to-speech uses FFmpeg's local flite voice. Caption file import is non-destructive: it creates a fresh text track and resolves overlapping cue timings deterministically.

## Recovery and media safety

- Projects save atomically; edits autosave to `<project>.autosave.json`.
- Opening a project with a newer autosave recovers it transparently.
- Missing media appears as an offline placeholder; relinking one path repairs every clip using it.
- Proxies are used for preview decode only; export always uses original media.
- Render caches are disposable and are not part of the project format.

## Automation channel

While running, Studio listens on `127.0.0.1:7899` for a line-oriented local control channel used by the verification harness:

```bash
printf 'scrub 5.2\nselect 5.2\nsplit\nundo\nexport\n' | nc -q 1 127.0.0.1 7899
```

`state` dumps machine-checkable UI/project state to stderr. The full verb list — `play`, `pause`, `scrub`, `select`, `split`, `undo`, `redo`, `save`, `zoomfit`, `compare`, `guide`, `settings`, `help`, `export`, `cancelexport`, `exportdialog`, `exportformat`, `clearselection`, `copy`, `paste`, `transition`, `keyframe`, `effect`, `addtext`, `addtrack`, `markin`, `markout`, `removebg`, `cover`, `captionsexport`, and about seventy more — exists so interactive behavior can be smoke-tested end-to-end in a virtual display. See the source (`src/bin/studio/main.rs`, `handle_control_command`) for the authoritative list.

See also the [CapCut feature audit](capcut-feature-audit.md) for the current parity matrix.
