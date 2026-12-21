# Command-line reference

The CLI binary is `rustcut`. During development invoke it as:

```bash
cargo run --bin rustcut -- COMMAND [ARGS]
```

After `cargo build`, `target/debug/rustcut` or `target/release/rustcut` can be
called directly. See [project-format.md](project-format.md) for the complete
project schema, timing model, validation rules, path portability, versioning,
and recovery semantics. Paths in project files are resolved relative to the
project file when loaded. Project-writing commands save atomically; commands without an
explicit output path overwrite the input project.

## Project and media commands

| Command | Purpose |
| --- | --- |
| `rustcut import MEDIA PROJECT.json [NAME]` | Probe media and create a new project containing it; still images import as five-second image clips |
| `rustcut validate PROJECT.json` | Parse and validate the project/timeline structure |
| `rustcut inspect MEDIA` | Print lenient ffprobe metadata as JSON; still images may report zero duration |
| `rustcut bundle PROJECT.json OUTPUT.tar.gz` | Copy referenced media into a portable gzipped tar bundle |
| `rustcut unbundle INPUT.tar.gz DIRECTORY` | Extract a bundle and rewrite media paths to the extraction directory |
| `rustcut demo [OUTPUT.mp4]` | Generate and export a small procedural demonstration project; this is separate from the bundled Matrix demo |

## Analysis commands

| Command | Purpose |
| --- | --- |
| `rustcut scenes MEDIA [THRESHOLD]` | Detect visual scene-cut times |
| `rustcut beats MEDIA` | Detect musical beat times |
| `rustcut silences MEDIA [THRESHOLD_DB] [MIN_DURATION]` | Detect silence intervals |
| `rustcut loudness MEDIA` | Measure integrated loudness |
| `rustcut waveform MEDIA [BUCKETS]` | Print peak-amplitude waveform buckets as JSON |

## Captions, covers, and markers

| Command | Purpose |
| --- | --- |
| `rustcut captions-export PROJECT.json OUTPUT.(srt\|vtt\|ass)` | Export text clips as captions |
| `rustcut captions-import INPUT.(srt\|vtt\|ass) PROJECT.json` | Import captions onto a fresh non-overlapping text track |
| `rustcut cover-set PROJECT.json TIME` | Set the project cover time in seconds |
| `rustcut cover-export PROJECT.json OUTPUT.png` | Render the cover frame, or the first frame when no cover is set |
| `rustcut markers-export PROJECT.json OUTPUT.(txt\|csv)` | Export markers as timecoded text or CSV |
| `rustcut markers-import PROJECT.json MARKERS.(txt\|csv) [--out OUTPUT.json]` | Append markers; use `--out` to avoid overwriting the input project |

Caption import sorts cues, resolves overlaps deterministically for the single
generated text track, drops unusable nested/tiny cues, and assigns collision-free
clip ids. Repeating an import creates another caption track rather than merging
into or overwriting the first one.

CSV markers use the header `time_seconds,name,color`; text markers use
`MM:SS.ss name` or `HH:MM:SS.ss name`.

## Preview and export commands

| Command | Purpose |
| --- | --- |
| `rustcut preview PROJECT.json TIME OUTPUT.ppm` | Render one CPU preview frame as PPM |
| `rustcut snapshot PROJECT.json TIME OUTPUT.png` | Render one full-resolution PNG frame |
| `rustcut gpu-snapshot PROJECT.json TIME OUTPUT.png` | Render one frame through the experimental GPU compositor |
| `rustcut frames-export PROJECT.json DIRECTORY [START END]` | Export a PNG frame sequence |
| `rustcut export PROJECT.json OUTPUT.(mp4\|mov\|webm\|gif) [START END] [OPTIONS]` | Export the composited timeline |
| `rustcut gpu-export PROJECT.json OUTPUT.mp4 [START END]` | Export through the experimental hybrid GPU path |
| `rustcut audio PROJECT.json [CACHE_DIR]` | Render the project audio mix into a cache directory |
| `rustcut audio-export PROJECT.json OUTPUT.(wav\|mp3\|m4a)` | Export only the final audio mix |
| `rustcut social-export PROJECT.json OUTPUT_DIR` | Export YouTube 16:9, vertical 9:16, and square 1:1 variants |

### Export options

Options may follow the optional `START END` range:

- `--codec C` — FFmpeg video encoder, for example `libx264`, `libx265`,
  `libaom-av1`, `prores_ks`, or `libvpx-vp9`
- `--preset P` — encoder preset; with AV1 this selects the quality/speed
  mapping internally
- `--crf N` — constant-quality target where the codec supports it
- `--size WIDTHxHEIGHT` — exact output dimensions
- `--aspect WIDTH:HEIGHT` — center-crop output to an aspect such as `9:16`
- `--watermark TEXT` — draw a small export watermark
- `--normalize` — two-pass loudness normalization
- `--quality low|medium|high|lossless` — CapCut-style quality shortcut;
  explicit `--crf`/`--preset` win when both are supplied
- `--fps N` — output frame rate

`webm` output is constrained to VP9/Opus. ProRes output uses PCM audio. GIF
output goes through palette generation. PNG frame sequences are exported with
`frames-export`; the interactive Studio PNG format is a single playhead
snapshot instead.

## Interchange commands

| Command | Purpose |
| --- | --- |
| `rustcut edl-export PROJECT.json OUTPUT.edl` | Export an EDL for simple video/audio edit exchange |
| `rustcut fcpxml-export PROJECT.json OUTPUT.fcpxml` | Export Final Cut Pro XML |
| `rustcut fcpxml-import INPUT.fcpxml PROJECT.json` | Import a supported FCPXML timeline into a new project |
| `rustcut otio-export PROJECT.json OUTPUT.otio` | Export OpenTimelineIO JSON |
| `rustcut otio-import INPUT.otio PROJECT.json` | Import a supported OTIO timeline into a new project |

Interchange formats are for editorial exchange, not perfect reproduction of
every Cut effect, keyframe, mask, or blend mode. Validate and inspect imported
projects before rendering.

## `edit` operations

General form:

```bash
rustcut edit PROJECT.json OPERATION [ARGS] [--out OUTPUT.json]
```

Without `--out`, the input project is overwritten after validation. Examples:

```bash
rustcut edit project.json split main-clip 4.0 --out edited.json
rustcut edit project.json transition main-clip dissolve 0.5 center --out edited.json
rustcut edit project.json keyframe main-clip opacity 0.0 0.0 linear --out edited.json
rustcut edit project.json effect main-clip chroma_key '{"color":"green","similarity":0.35}' --out edited.json
```

Times are seconds. Clip-local keyframe times start at zero for the beginning of
that clip. Boolean values accept `1/0`, `true/false`, `on/off`, or `yes/no` where
noted.

| Operation | Arguments and behavior |
| --- | --- |
| `split` | `CLIP_ID AT` — split one clip at a timeline position |
| `move` | `CLIP_ID START` — move within its current track |
| `trim-start` | `CLIP_ID START` — move the clip start, preserving its end |
| `trim-end` | `CLIP_ID END` — move the clip end, preserving its start |
| `opacity` | `CLIP_ID VALUE` — set opacity |
| `volume` | `CLIP_ID VALUE` — set clip volume |
| `pan` | `CLIP_ID VALUE` — set stereo pan |
| `rename` | `CLIP_ID NAME` — rename a clip |
| `remove` | `CLIP_ID` — delete without rippling later clips |
| `ripple-delete` | `CLIP_ID` — delete and close the resulting timeline gap |
| `duplicate` | `CLIP_ID` — duplicate after the source clip when space permits |
| `slip` | `CLIP_ID SOURCE_DELTA` — move the source window without moving the timeline clip |
| `speed` | `CLIP_ID SPEED` — set constant playback speed |
| `reverse` | `CLIP_ID BOOLEAN` — toggle reverse playback |
| `optical-flow` | `CLIP_ID BOOLEAN` — enable motion-interpolated slow motion where supported |
| `enable` / `disable` | `CLIP_ID` — toggle whether the clip participates in render |
| `fit-mode` | `CLIP_ID fit\|fill\|stretch\|blur-fill` — choose canvas fitting |
| `close-gap` | `CLIP_ID` — close the gap immediately before the clip |
| `ripple-insert` | `AT DURATION` — insert timeline time across tracks |
| `add-clip` | `TRACK_ID MEDIA_PATH START DURATION` — append media as a new clip |
| `add-text` | `TRACK_ID TEXT START DURATION` — add a text clip |
| `transition` | `CLIP_ID KIND DURATION [center\|start\|end]`, or `CLIP_ID none` |
| `effect` | `CLIP_ID EFFECT_KIND [PARAMS_JSON]` — append an effect |
| `effect-clear` | `CLIP_ID` — remove all effects from a clip |
| `keyframe` | `CLIP_ID PROPERTY TIME VALUE [linear\|hold\|ease-in\|ease-out\|ease-in-out]` |
| `keyframe-clear` | `CLIP_ID PROPERTY` — remove one keyframed property |
| `freeze` | `CLIP_ID AT DURATION` — extract a frame and insert a freeze segment |
| `animate` | `CLIP_ID PRESET` — apply a keyframed animation preset |
| `roll-edit` | `CLIP_ID DELTA` — move a shared cut boundary |
| `slide-edit` | `CLIP_ID DELTA` — move a clip inside its neighbors without changing their outer span |
| `loop` / `unloop` | `CLIP_ID` — toggle source looping |
| `cut-silence` | `CLIP_ID [THRESHOLD_DB] [MIN_DURATION]` — remove silent source ranges as one batch and ripple the timeline |
| `split-scenes` | `CLIP_ID [THRESHOLD]` — split at detected scene cuts, right to left |

Animation preset names are snake_case serde names such as `fade_in`,
`zoom_in`, `slide_in_left`, `rotate_in`, `spin`, `bounce_in`, `shake`,
`ken_burns`, `typewriter`, and `fade_up`. Effect and transition names are also
snake_case serde names, for example `fade_in`, `chroma_key`, `color_correct`,
`dissolve`, `wipe_left`, `circle_open`, and `fade_black`.

## Optional speech tooling

Studio transcription and filler cleanup use local Python scripts:

```bash
python3 -m pip install -r requirements.txt
python3 scripts/transcribe.py INPUT_MEDIA OUTPUT.srt [model] [words]
python3 scripts/fillers.py INPUT_MEDIA [START END]
```

`transcribe.py` defaults to the `tiny` faster-whisper model. `fillers.py` uses
`WHISPER_MODEL` when set and prints `start end word` lines for detected filler
words. `RUSTCUT_TRANSCRIBE` can point Studio at a compatible transcription
script. These dependencies are optional; Rust builds and exports do not require
them.

## Bundled asset regeneration

The demo and generated asset set is reproducible:

```bash
python3 scripts/update-matrix-film.py
python3 scripts/generate-stickers.py
python3 scripts/generate-confetti-lottie.py
bash scripts/generate-sounds.sh
```

The Matrix script downloads the exact archived trailer copy and verifies its
SHA-256 before editing it; the footage remains restricted Warner Bros. material
as documented in [examples/demo/CREDITS.md](../examples/demo/CREDITS.md).
Stickers, confetti, and sounds are original generated project assets.
Noise-based sounds use fixed seeds, and the sticker/confetti generators are
deterministic.
