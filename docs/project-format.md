# Project JSON format

Cut projects are plain JSON documents, conventionally named `*.project.json`.
They are the single source of truth for Studio, the legacy research UI, the
CLI, preview, and export. The Rust structs in `src/model.rs` remain the
normative implementation; this document describes the stable meaning of the
format for users and external tools.

## Schema versioning

Current `schema_version` is **2**.

- Files with version 0/1 or missing newly added optional fields load through
  serde defaults and are normalized to version 2 in memory.
- Files with a version newer than 2 are rejected explicitly instead of being
  silently misread.
- There is not yet a large migration framework because schema changes so far
  have been additive/defaultable. A breaking change must increment the version
  and document migration here.

## Minimal example

```json
{
  "schema_version": 2,
  "id": "example",
  "name": "Example edit",
  "canvas": { "width": 1280, "height": 720, "background": "black" },
  "frame_rate": 30.0,
  "master_volume": 1.0,
  "master_keyframes": [],
  "markers": [],
  "cover_time": null,
  "media_pool": [],
  "tracks": []
}
```

A new empty project can be edited but does not pass strict export validation;
strict validation requires at least one clip.

## Top-level fields

| Field | Meaning |
| --- | --- |
| `schema_version` | Format version described above |
| `id`, `name` | Unique object id and display name |
| `canvas.width`, `canvas.height` | Output dimensions; both must be positive even integers |
| `canvas.background` | Canvas background color |
| `frame_rate` | Timeline/output frame rate; finite and positive |
| `master_volume` | Final mix multiplier |
| `master_keyframes` | Timeline-time master-volume automation |
| `markers` | Named timeline points used for notes, chapters, and snapping |
| `cover_time` | Optional poster-frame timeline position; `null` uses the default/first frame behavior |
| `media_pool` | Imported assets not necessarily placed on the timeline |
| `tracks` | Ordered timeline lanes |

## Markers and media pool

Markers are objects with `id`, `name`, timeline `time` in seconds, and a color
string used by the UI. `media_pool` entries use the same `asset` object shape as
clip assets (`path`, optional `proxy_path`, and `type`); entries may be present
without yet appearing in any track.

## Tracks

```json
{
  "id": "video-main",
  "name": "Video",
  "kind": "video",
  "muted": false,
  "visible": true,
  "solo": false,
  "locked": false,
  "volume": 1.0,
  "volume_keyframes": [],
  "ducking": 0.0,
  "height": 42.0,
  "clips": []
}
```

`kind` is one of `video`, `audio`, `text`, `sticker`, or `adjustment`. Video
tracks form the base/overlay visual stack, audio tracks mix sound, text tracks
hold caption/title clips, sticker tracks hold overlay graphics, and adjustment
tracks post-process visual content below them.

`visible` controls visual compositing independently of `muted`. `solo`, track
`volume`, `volume_keyframes`, and `ducking` participate in audio mixing.
`height` is a UI lane height, not render geometry.

## Clips

A representative media clip:

```json
{
  "id": "sky",
  "name": "Matrix fight",
  "enabled": true,
  "color": null,
  "asset": {
    "path": "matrix-film.mp4",
    "proxy_path": null,
    "type": "video"
  },
  "text_content": null,
  "text_style": null,
  "timeline_start": 0.0,
  "duration": 4.0,
  "source_in": 0.0,
  "speed": 1.0,
  "maintain_pitch": true,
  "reverse": false,
  "loop_source": false,
  "freeze_frame": null,
  "optical_flow": false,
  "fit_mode": "fit",
  "crop": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
  "mask": null,
  "transition_out": null,
  "blend_mode": "normal",
  "transform": {
    "x": 0.0,
    "y": 0.0,
    "scale_x": 1.0,
    "scale_y": 1.0,
    "rotation_degrees": 0.0,
    "anchor_x": 0.5,
    "anchor_y": 0.5,
    "flip_horizontal": false,
    "flip_vertical": false
  },
  "opacity": 1.0,
  "volume": 1.0,
  "pan": 0.0,
  "effects": [],
  "keyframes": [],
  "group_id": null
}
```

### Time model

Three time spaces are deliberately distinct:

- **timeline time** — `timeline_start` to `timeline_start + duration`
- **source time** — media time beginning at `source_in`
- **clip-local time** — zero at the clip start, used by clip keyframes

Source consumption is:

```text
source_out = source_in + duration * speed
```

Forward playback consumes that source window forward; `reverse` consumes the
same window backward. `speed` changes source consumption without moving the
timeline bounds. `maintain_pitch` chooses pitch-preserving audio speed when
possible. `loop_source` repeats source media when the requested source window
exceeds the media length. `freeze_frame` is clip-local seconds and renders one
extracted source frame for the whole clip.

### Asset types

`asset.type` is snake_case:

| Type | Meaning |
| --- | --- |
| `video` | Video file or network stream |
| `audio` | Audio-only file |
| `image` | Still image with an explicit timeline duration |
| `text` | Text clip; `asset.path` is normally empty and `text_content` carries the text |
| `generated` | Generated solid/color clip; the clip color supplies the content |
| `compound` | Nested project JSON rendered recursively as a clip source |
| `lottie` | Lottie JSON vector animation rasterized with alpha |

`proxy_path` is an optional lower-cost preview representation. Export uses the
canonical source path. Empty text asset paths must remain empty; they are not
treated as project-directory paths.

### Text clips

Text clips use `asset.type: "text"`, normally an empty `asset.path`, and carry
their string in `text_content`. `text_style` has serde defaults for every
field, so external tools may supply only the fields they change:

| Field | Meaning/default |
| --- | --- |
| `font_file` | Optional font file path; `null` uses the renderer default font resolution |
| `font_size` | Pixel size, default `48` |
| `color` | Fill color, default `white` |
| `border_color` / `border_width` | Outline color/width, defaults `black`/`2` |
| `line_spacing` | Extra line spacing, default `0` |
| `align` | `left`, `center`, or `right`; default `center` |
| `shadow_x` / `shadow_y` / `shadow_color` | Shadow offset/color, defaults `0`/`2`/`black@0.6` |
| `background_color` / `box_padding` | Text-box backing and padding, defaults transparent (`black@0`)/`0` |

Colors use the color syntax accepted by the render pipeline; `@alpha` suffixes
such as `black@0.6` represent transparency. Font paths resolve like other
project-relative paths when they are relative.

### Generated and compound clips

A `generated` clip is a solid/color layer whose `clip.color` value supplies the
content. A `compound` clip points at another project JSON file and renders that
nested project recursively as a clip source; nested media paths remain relative
to the nested project file.

### Geometry and compositing

- `transform.x/y` are canvas-pixel offsets from the centered default position.
- `scale_x/y`, `rotation_degrees`, flips, and normalized `anchor_x/y` define
  layer geometry.
- `crop` edges are normalized source fractions and must leave positive area.
- `fit_mode` is `fit`, `fill`, `stretch`, or `blur_fill`.
- `blend_mode` is one of the 14 snake_case blend modes exposed by
  `BlendMode::all()`.
- `opacity` is 0..1, `volume` is 0..10, and `pan` is -1..1.

### Masks

Masks are normalized to the clip rectangle:

```json
{
  "kind": "rectangle",
  "x": 0.25,
  "y": 0.25,
  "width": 0.5,
  "height": 0.5,
  "feather": 0.05,
  "rotation_degrees": 0.0,
  "points": [],
  "invert": false
}
```

Kinds are `rectangle`, `ellipse`, `linear`, `mirror`, `rounded`, `star`,
`polygon`, `heart`, and `diamond`. Polygon points are normalized `[x,y]`
pairs. `invert` flips coverage after feathering.

### Transitions

`transition_out` belongs to the left/outgoing clip and requires the next clip
on the same track to be exactly adjacent:

```json
{
  "id": "tr1",
  "kind": "dissolve",
  "duration": 0.7,
  "alignment": "center"
}
```

`alignment` is `center`, `start`, or `end` and controls how the transition
handle is distributed between outgoing and incoming media. Duration must fit
both adjacent clips. The 42 transition kind names are snake_case serde values;
see `TransitionKind::all()` in `src/model.rs`.

### Effects

Effects are ordered entries:

```json
{
  "id": "effect-1",
  "kind": "chroma_key",
  "enabled": true,
  "params": { "color": "green", "similarity": 0.35 }
}
```

`kind` is a snake_case `EffectKind`. `params` is effect-specific JSON; missing
or `null` parameters use renderer defaults. Effect-parameter keyframes use
property names understood by the render engine. Because parameters are inherently
effect-specific, `src/render/ffmpeg.rs` is the authoritative reference for the
currently implemented keys. The custom FFmpeg filter variant is externally
tagged as `"kind": {"custom":"eq=brightness=0.1"}` and accepts only the
constrained single-chain syntax described in [cli.md](cli.md#effect-transition-and-animation-catalogs).

### Keyframes

```json
{
  "property": "opacity",
  "points": [
    { "time": 0.0, "value": 0.0, "easing": "linear", "bezier": null },
    { "time": 1.0, "value": 1.0, "easing": "ease_out", "bezier": null }
  ]
}
```

Clip keyframe times are clip-local seconds and must lie inside the clip. Easing
is `linear`, `ease_in`, `ease_out`, `ease_in_out`, `bezier`, or `hold`; Bezier
tracks carry `[x1,y1,x2,y2]` in `bezier`. Track/master automation uses timeline
time rather than clip-local time.

## Paths, saving, and recovery

- Relative media paths are resolved against the project file's directory, never
  the process working directory.
- On save, assets inside the project directory tree are written back as
  project-relative paths, making the folder movable as a unit.
- Saving is atomic through a temporary file and rename.
- When overwriting an existing file, the previous version is copied to
  `*.json.bak`; interactive Studio additionally maintains autosave recovery.
- `bundle`/`unbundle` copies referenced timeline media, media-pool assets, and
  custom text fonts into a portable tar.gz archive. Compound clips are scanned
  recursively, so their media/fonts are bundled and their internal references
  rewritten too; extracted projects resolve those resources beside the
  extracted project files.

## Validation rules

Strict validation rejects:

- zero/odd canvas dimensions or invalid frame rates
- a strict export project with no clips
- duplicate ids across projects, markers, tracks, clips, and transitions
- non-finite or negative timeline/source times, non-positive durations/speeds
- overlapping clips on a track
- transitions without a following adjacent clip or with excessive duration
- crop/mask values outside their valid normalized ranges
- invalid opacity, volume, pan, text, transform, or keyframe values

Use `rustcut validate PROJECT.json` for edit validation: it permits a
structurally valid empty timeline while a project is being assembled. Export
and render paths apply strict validation and still reject empty timelines.
