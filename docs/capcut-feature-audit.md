# CapCut feature audit

This is the current clean-room parity map for CapCut-style editing features.
It separates what Cut implements locally, what is intentionally approximated,
and what remains a proprietary-cloud non-goal. It is a product audit, not a
copy of CapCut code or assets.

## Editing workflow

| CapCut capability | Cut status |
| --- | --- |
| Multitrack video/audio/text editing | Implemented in the model, Studio, CLI preview, and export pipeline |
| Trim, split, move, ripple delete/insert, close gaps | Implemented transactionally with undo/redo |
| Roll, slip, slide, nudge, freeze, reverse, speed, speed ramps | Implemented; optical-flow interpolation is available where FFmpeg supports it |
| Copy/paste clips and attributes, grouping, compound clips | Implemented |
| Multicam grouping, audio synchronization, angle cutting | Implemented locally |
| Proxies, filmstrips, waveform lanes, skimming, adaptive playback | Implemented |
| Project covers/posters | Implemented in the project model, CLI, and Studio settings |

## Visual editing

| CapCut capability | Cut status |
| --- | --- |
| Transitions | 42 transition types implemented through native xfade or compatible blend graphs, with editable duration/alignment |
| Effects and filters | Broad local stack: color, blur/sharpen, noise, vignette, pixelate, glitch, VHS, old film, scanlines, mirror, lens, stroke, corner radius, LUT, curves, levels, wheels, chroma key and more |
| Adjustments | Adjustment-layer clips plus brightness/contrast/saturation/gamma/temperature/tint, color balance, selective color, lift/gamma/gain, vibrance, dehaze |
| Crop, resize, fit/fill/stretch/blurred background, flip, rotation | Implemented |
| Masks | Rectangle, ellipse, linear, mirror, rounded, star, polygon, heart and diamond masks with feather/rotation/inversion |
| Blend modes | Normal, add, multiply, screen, overlay, darken, lighten, difference, exclusion, hard/soft light, burn, dodge, subtract |
| Animation presets and keyframes | Fade, zoom, slide, rotate, spin, bounce, shake, Ken Burns, typewriter and editable cubic-bezier/hold/eased keyframes |
| Chroma key/green screen | Implemented and keyframeable |
| Automatic background removal | Implemented locally for uniform/solid backgrounds by color analysis; complex neural matting remains a gap |
| Motion tracking | Local template, face-following, and planar tracking; production-grade object tracking remains a gap |
| Beauty/retouch | Skin smoothing and face blur exist; makeup, reshape, body manipulation and digital humans are non-goals/gaps |

## Text, captions, stickers, templates

| CapCut capability | Cut status |
| --- | --- |
| Text titles, lower thirds, captions, styles, borders, shadows, backgrounds | Implemented |
| Text templates | Implemented presets plus a social hook template |
| Stickers | Implemented as vector/raster image clips with bundled open stickers |
| Auto captions | Studio uses optional local faster-whisper transcription; the research UI can use whisper.cpp; word-chunked caption mode implemented |
| Caption import/export | SRT, WebVTT, and ASS import/export |
| Text-to-speech | Studio uses FFmpeg flite locally; the research UI can use Piper or espeak |
| Lottie/vector animation | Implemented through rlottie |
| Commercial template marketplace | Non-goal; open templates can be added as ordinary project files |

## Audio

| CapCut capability | Cut status |
| --- | --- |
| Multitrack mixing, volume/pan automation, fades, ducking | Implemented |
| Waveforms, loudness measurement, normalization | Implemented; Studio exposes clip/project loudness actions |
| Noise reduction/gate, deesser, voice enhancement | Implemented through FFmpeg audio filters |
| Pitch shift, EQ, compression, reverb, chorus/flanger/tremolo/vibrato, distortion, bitcrusher, stereo width, channel mapping | Implemented as editable effects |
| Vocal removal/isolation | Implemented with local center-channel DSP approximations, not a neural stem separator |
| Royalty-free music and sound effects | Bundled generated local sounds; commercial streaming/music catalog is a non-goal |

## Smart/platform tools

| CapCut capability | Cut status |
| --- | --- |
| Scene detection/split | Implemented |
| Silence cutting | Implemented |
| Filler-word cutting | Implemented where transcription is available |
| Beat detection/markers | Implemented |
| Auto-reframe | Implemented using local motion analysis |
| Auto white balance | Implemented using local frame analysis |
| Safe-area/platform guides | Implemented, including vertical platform zones |
| Social canvas sizes | 16:9, 9:16, 1:1 and 4:5 presets implemented |
| Platform export presets | YouTube, TikTok/vertical, X and archive presets in Studio |
| Multi-size social batch export | `rustcut social-export` writes YouTube 16:9, vertical 9:16, and square 1:1 outputs in one command |
| Direct upload/share to social platforms | Not implemented; export files are produced locally without account integration |

## Deliberate clean-room non-goals and remaining gaps

- no ByteDance code, assets, keys, telemetry, ads, account enforcement, or server protocol compatibility
- no proprietary effect/marketplace/catalog cloning
- no cloud collaboration/team spaces
- no cloud text-to-video, avatar generation, or proprietary AI image generation
- no production neural object segmentation, beauty/makeup/reshape, or digital-human pipeline
- HDR is tone-mapped into BT.709 rather than a complete scene-referred HDR pipeline

The open-source direction is to implement every useful editing primitive locally
and scriptably, while replacing cloud/catalog features with open formats,
local models, generated assets, and user-owned media.
