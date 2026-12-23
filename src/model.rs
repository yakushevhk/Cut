//! The project model: serializable document types for a video edit.
//!
//! A `Project` is a canvas (width/height/background/frame rate), a set of
//! `Track`s (video/overlay/text/adjustment/audio) each holding `Clip`s,
//! plus markers and a media pool. Clips reference source media by path,
//! carry trim/speed/transform/crop/effects/mask/blend/keyframes and
//! transitions. Everything is plain data with serde derives — a project
//! file is JSON and the render pipeline consumes only this model.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::Path;

pub type Seconds = f64;

/// Current project-file schema version. Versions 0/1 are accepted and
/// normalized through serde defaults; newer files are rejected rather than
/// silently misread by an older editor.
pub const CURRENT_SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq)]
pub enum ValidationError {
    InvalidCanvas,
    InvalidFrameRate,
    EmptyTimeline,
    DuplicateId(String),
    InvalidClip {
        id: String,
        reason: &'static str,
    },
    OverlappingClips {
        track: String,
        first: String,
        second: String,
    },
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCanvas => write!(f, "canvas dimensions must be positive even integers"),
            Self::InvalidFrameRate => write!(f, "frame rate must be finite and positive"),
            Self::EmptyTimeline => write!(f, "project contains no clips"),
            Self::DuplicateId(id) => write!(f, "duplicate object id: {id}"),
            Self::InvalidClip { id, reason } => write!(f, "invalid clip {id}: {reason}"),
            Self::OverlappingClips {
                track,
                first,
                second,
            } => {
                write!(f, "clips {first} and {second} overlap on track {track}")
            }
        }
    }
}

impl std::error::Error for ValidationError {}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
/// A video editing project: canvas, tracks, markers and media pool.
///
/// Serialized as JSON in `.project.json` files; the single source of
/// truth consumed by both the preview compositor and the ffmpeg export
/// pipeline.
pub struct Project {
    #[serde(default)]
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub canvas: Canvas,
    pub frame_rate: f64,
    #[serde(default = "default_master_volume")]
    pub master_volume: f64,
    #[serde(default)]
    pub master_keyframes: Vec<KeyframeTrack>,
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// Timeline position of the project cover/poster frame, like CapCut's
    /// draft cover. `None` uses the first frame.
    #[serde(default)]
    pub cover_time: Option<f64>,
    /// Imported media not necessarily placed on the timeline yet — the
    /// editor's media bin. Assets referenced by timeline clips are part of
    /// the bin implicitly even when absent here.
    #[serde(default)]
    pub media_pool: Vec<AssetRef>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub background: String,
}

fn default_track_height() -> f64 {
    42.0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
/// One layer of the timeline. `kind` decides how its clips composite:
/// video tracks form the base, overlays/text draw above, adjustment
/// tracks post-process everything below them, audio tracks mix sound.
pub struct Track {
    pub id: String,
    pub name: String,
    pub kind: TrackKind,
    #[serde(default)]
    pub muted: bool,
    /// Visual visibility is independent from audio muting: hiding a video
    /// track removes it from the composite while muting only silences it.
    #[serde(default = "default_track_visible")]
    pub visible: bool,
    #[serde(default)]
    pub solo: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default = "default_track_volume")]
    pub volume: f64,
    #[serde(default)]
    pub volume_keyframes: Vec<KeyframeTrack>,
    #[serde(default)]
    pub ducking: f64,
    #[serde(default = "default_track_height")]
    pub height: f64,
    pub clips: Vec<Clip>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
/// A named point on the timeline (beat, scene cut, note). Markers
/// participate in snapping.
pub struct Marker {
    pub id: String,
    pub name: String,
    pub time: Seconds,
    #[serde(default = "default_marker_color")]
    pub color: String,
}

fn default_track_volume() -> f64 {
    1.0
}

fn default_master_volume() -> f64 {
    1.0
}

fn default_marker_color() -> String {
    "orange".into()
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    Video,
    Audio,
    Text,
    Sticker,
    Adjustment,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TextStyle {
    pub font_file: Option<String>,
    pub font_size: f64,
    pub color: String,
    pub border_color: String,
    pub border_width: f64,
    pub line_spacing: f64,
    #[serde(default)]
    pub align: TextAlign,
    #[serde(default)]
    pub shadow_x: f64,
    #[serde(default = "default_shadow_y")]
    pub shadow_y: f64,
    #[serde(default = "default_shadow_color")]
    pub shadow_color: String,
    #[serde(default)]
    pub background_color: String,
    #[serde(default)]
    pub box_padding: f64,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_file: None,
            font_size: 48.0,
            color: "white".into(),
            border_color: "black".into(),
            border_width: 2.0,
            line_spacing: 0.0,
            align: TextAlign::Center,
            shadow_x: 0.0,
            shadow_y: 2.0,
            shadow_color: "black@0.6".into(),
            background_color: "black@0".into(),
            box_padding: 0.0,
        }
    }
}

fn default_shadow_y() -> f64 {
    2.0
}

fn default_shadow_color() -> String {
    "black@0.6".into()
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
/// Photoshop-style layer blend modes. `Normal` is source-over alpha
/// compositing; the rest are separable channel math applied before the
/// alpha merge — matching both ffmpeg's blend filter modes and the CPU
/// compositor's implementation, which are validated against each other.
pub enum BlendMode {
    #[default]
    Normal,
    Add,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    Difference,
    Exclusion,
    HardLight,
    SoftLight,
    Burn,
    Dodge,
    Subtract,
}

impl BlendMode {
    pub fn all() -> Vec<BlendMode> {
        vec![
            BlendMode::Normal,
            BlendMode::Add,
            BlendMode::Multiply,
            BlendMode::Screen,
            BlendMode::Overlay,
            BlendMode::Darken,
            BlendMode::Lighten,
            BlendMode::Difference,
            BlendMode::Exclusion,
            BlendMode::HardLight,
            BlendMode::SoftLight,
            BlendMode::Burn,
            BlendMode::Dodge,
            BlendMode::Subtract,
        ]
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MaskKind {
    Rectangle,
    Ellipse,
    Linear,
    Mirror,
    Rounded,
    Star,
    Polygon,
    Heart,
    Diamond,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
/// An alpha mask limiting where a clip is visible. Rectangle, ellipse
/// and freeform polygon kinds, with feather, rotation and inversion.
/// Unlike crop, masks reveal in place — the layer keeps its position.
/// Alpha mask: geometric shape plus feathering, optionally keyframed.
/// `inverted` flips coverage after feathering rather than negating the
/// shape, so a feathered inverted mask keeps a smooth zero at the shape
/// boundary instead of a hard line.
pub struct Mask {
    pub kind: MaskKind,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub feather: f64,
    #[serde(default)]
    pub rotation_degrees: f64,
    #[serde(default)]
    pub points: Vec<[f64; 2]>,
    pub invert: bool,
}

impl Default for Mask {
    fn default() -> Self {
        Self {
            kind: MaskKind::Rectangle,
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            feather: 0.0,
            rotation_degrees: 0.0,
            points: Vec::new(),
            invert: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TransitionAlignment {
    #[default]
    Center,
    Start,
    End,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
/// An outbound transition from a clip into the next clip on the same
/// track, blended over `duration` seconds.
pub struct Transition {
    pub id: String,
    pub kind: TransitionKind,
    pub duration: Seconds,
    #[serde(default)]
    pub alignment: TransitionAlignment,
}

impl TransitionKind {
    pub fn from_name(name: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(name.to_string())).ok()
    }

    pub fn all() -> Vec<TransitionKind> {
        vec![
            TransitionKind::Dissolve,
            TransitionKind::FadeBlack,
            TransitionKind::FadeWhite,
            TransitionKind::WipeLeft,
            TransitionKind::WipeRight,
            TransitionKind::WipeUp,
            TransitionKind::WipeDown,
            TransitionKind::SlideLeft,
            TransitionKind::SlideRight,
            TransitionKind::SlideUp,
            TransitionKind::SlideDown,
            TransitionKind::CircleOpen,
            TransitionKind::CircleClose,
            TransitionKind::CircleCrop,
            TransitionKind::RectCrop,
            TransitionKind::Distance,
            TransitionKind::Radial,
            TransitionKind::SmoothLeft,
            TransitionKind::SmoothRight,
            TransitionKind::SmoothUp,
            TransitionKind::SmoothDown,
            TransitionKind::VertOpen,
            TransitionKind::VertClose,
            TransitionKind::HorzOpen,
            TransitionKind::HorzClose,
            TransitionKind::Pixelize,
            TransitionKind::DiagTl,
            TransitionKind::DiagTr,
            TransitionKind::DiagBl,
            TransitionKind::DiagBr,
            TransitionKind::HlSlice,
            TransitionKind::HrSlice,
            TransitionKind::VuSlice,
            TransitionKind::VdSlice,
            TransitionKind::FadeGrays,
            TransitionKind::WipeTl,
            TransitionKind::WipeTr,
            TransitionKind::WipeBl,
            TransitionKind::WipeBr,
            TransitionKind::SqueezeH,
            TransitionKind::SqueezeV,
            TransitionKind::HBlur,
        ]
    }

    pub fn name(&self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| format!("{self:?}"))
            .replace('_', " ")
    }
}

impl Transition {
    pub fn incoming_handle(&self) -> Seconds {
        match self.alignment {
            TransitionAlignment::Center => self.duration / 2.0,
            TransitionAlignment::Start => 0.0,
            TransitionAlignment::End => self.duration,
        }
    }

    pub fn outgoing_handle(&self) -> Seconds {
        match self.alignment {
            TransitionAlignment::Center => self.duration / 2.0,
            TransitionAlignment::Start => self.duration,
            TransitionAlignment::End => 0.0,
        }
    }

    pub fn offset_within_outgoing(&self, outgoing_duration: Seconds) -> Seconds {
        match self.alignment {
            TransitionAlignment::Center => outgoing_duration - self.duration / 2.0,
            TransitionAlignment::Start => outgoing_duration,
            TransitionAlignment::End => outgoing_duration - self.duration,
        }
        .max(0.0)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
/// Transition shapes. Each variant maps to exactly one ffmpeg xfade
/// name where ffmpeg has a native equivalent; the rest are implemented
/// as blend-graph combinations. Adding a kind means updating the ffmpeg
/// mapping, the GPU compositor, and the validation matrix together —
/// the three paths must stay pixel-compatible or preview drifts from
/// export.
pub enum TransitionKind {
    FadeBlack,
    FadeWhite,
    Dissolve,
    WipeLeft,
    WipeRight,
    WipeUp,
    WipeDown,
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    CircleOpen,
    CircleClose,
    CircleCrop,
    RectCrop,
    Distance,
    Radial,
    SmoothLeft,
    SmoothRight,
    SmoothUp,
    SmoothDown,
    VertOpen,
    VertClose,
    HorzOpen,
    HorzClose,
    Pixelize,
    DiagTl,
    DiagTr,
    DiagBl,
    DiagBr,
    HlSlice,
    HrSlice,
    VuSlice,
    VdSlice,
    FadeGrays,
    WipeTl,
    WipeTr,
    WipeBl,
    WipeBr,
    SqueezeH,
    SqueezeV,
    #[serde(rename = "hblur")]
    HBlur,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
/// Fractional insets (0..1) cut from each edge of the source frame.
/// Note crop physically recenters the layer when composited — use a
/// mask for in-place reveals.
pub struct Crop {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}

fn default_track_visible() -> bool {
    true
}

fn default_clip_opacity() -> f64 {
    1.0
}

fn default_clip_enabled() -> bool {
    true
}

impl Default for Crop {
    fn default() -> Self {
        Self {
            left: 0.0,
            right: 0.0,
            top: 0.0,
            bottom: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum FitMode {
    #[default]
    Fit,
    Fill,
    Stretch,
    BlurFill,
}


/// serde(default) only covers a missing field; project files written by
/// other tools (or hand-edited) often carry explicit nulls, which then fail
/// the whole load. Treat null the same as absent for defaulted fields.
fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de> + Default,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
/// A segment of media (or generated content) on a track.
///
/// Position on the timeline is `timeline_start`..`timeline_start` +
/// `duration`; `source_start`/`source_end` trim into the source media.
/// Speed, reverse, transform, crop, effects, masks, keyframes and the
/// outbound transition all live here.
/// One piece of media (or generated content) placed on the timeline.
///
/// Time bookkeeping uses three coordinate spaces the whole codebase must
/// not confuse: **timeline** time (where the clip sits in the project),
/// **source** time (where in the media the content comes from, `in_point`
/// relative), and **composition** time (what a viewer sees, speed-mapped).
/// `speed` rescales source consumption without moving the timeline bounds;
/// keyframes on animatable properties are stored in clip-local timeline
/// seconds and retimed by commands when the clip's timing changes.
pub struct Clip {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_clip_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub color: Option<String>,
    pub asset: AssetRef,
    #[serde(default)]
    pub text_content: Option<String>,
    #[serde(default)]
    pub text_style: Option<TextStyle>,
    pub timeline_start: Seconds,
    pub duration: Seconds,
    pub source_in: Seconds,
    pub speed: f64,
    /// When true (default) speed changes preserve pitch via atempo, like
    /// OpenCut's maintainPitch. When false the audio repitches tape-style
    /// (chipmunk/slowed), implemented with timestamp rescaling.
    #[serde(default = "default_true")]
    pub maintain_pitch: bool,
    #[serde(default, deserialize_with = "null_default")]
    pub reverse: bool,
    /// Repeat the source media when the clip duration times speed consumes
    /// more source time than the media has, instead of freezing or failing.
    #[serde(default, deserialize_with = "null_default")]
    pub loop_source: bool,
    /// When set, the clip renders as a still frame captured this many
    /// seconds into the clip (source_time = source_in + freeze_frame*speed)
    /// instead of playing — CapCut's freeze frame. Frozen clips are silent.
    #[serde(default)]
    pub freeze_frame: Option<Seconds>,
    #[serde(default, deserialize_with = "null_default")]
    pub optical_flow: bool,
    #[serde(default, deserialize_with = "null_default")]
    pub fit_mode: FitMode,
    #[serde(default, deserialize_with = "null_default")]
    pub crop: Crop,
    #[serde(default)]
    pub mask: Option<Mask>,
    #[serde(default)]
    pub transition_out: Option<Transition>,
    #[serde(default, deserialize_with = "null_default")]
    pub blend_mode: BlendMode,
    #[serde(default, deserialize_with = "null_default")]
    pub transform: Transform,
    #[serde(default = "default_clip_opacity")]
    pub opacity: f64,
    #[serde(default = "default_clip_opacity")]
    pub volume: f64,
    #[serde(default, deserialize_with = "null_default")]
    pub pan: f64,
    #[serde(default, deserialize_with = "null_default")]
    pub effects: Vec<Effect>,
    #[serde(default, deserialize_with = "null_default")]
    pub keyframes: Vec<KeyframeTrack>,
    #[serde(default)]
    pub group_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AssetRef {
    pub path: String,
    #[serde(default)]
    pub proxy_path: Option<String>,
    #[serde(rename = "type")]
    pub media_type: AssetType,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AssetType {
    Video,
    Audio,
    Image,
    Text,
    Generated,
    Compound,
    /// Lottie vector animation JSON — rasterized frame-by-frame through
    /// rlottie at render time, composited with alpha like any overlay.
    Lottie,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
/// Spatial placement of a clip inside the canvas: position, scale,
/// rotation and flips. All keyframable.
pub struct Transform {
    pub x: f64,
    pub y: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub rotation_degrees: f64,
    pub anchor_x: f64,
    pub anchor_y: f64,
    #[serde(default)]
    pub flip_horizontal: bool,
    #[serde(default)]
    pub flip_vertical: bool,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation_degrees: 0.0,
            anchor_x: 0.5,
            anchor_y: 0.5,
            flip_horizontal: false,
            flip_vertical: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
/// One entry in a clip's effect chain, applied in order.
/// `params` are effect-specific and keyframable per-parameter.
pub struct Effect {
    pub id: String,
    pub kind: EffectKind,
    #[serde(default = "default_clip_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub params: Value,
}

impl Effect {
    /// Baseline editable parameters for a newly added effect. Effects start
    /// near-neutral where they represent corrections, and at a visible but
    /// conservative amount where they represent stylization.
    pub fn default_params(kind: &EffectKind) -> Value {
        match kind {
            EffectKind::Brightness => serde_json::json!({"amount": 0.0}),
            EffectKind::Contrast | EffectKind::Saturation | EffectKind::Gamma => {
                serde_json::json!({"amount": 1.0})
            }
            EffectKind::Temperature => serde_json::json!({"kelvin": 6500.0, "mix": 1.0}),
            EffectKind::Tint => serde_json::json!({"color": "#ffffff"}),
            EffectKind::Blur => serde_json::json!({"sigma": 2.0}),
            EffectKind::Sharpen => serde_json::json!({"amount": 1.0}),
            EffectKind::HueRotate => serde_json::json!({"degrees": 90.0}),
            EffectKind::Vignette => serde_json::json!({"angle": 0.7}),
            EffectKind::Noise => serde_json::json!({"strength": 10.0}),
            EffectKind::Pixelate => serde_json::json!({"size": 8.0}),
            EffectKind::Stabilize => serde_json::json!({"range": 16.0}),
            EffectKind::MotionBlur => serde_json::json!({"frames": 3.0}),
            EffectKind::Lut => serde_json::json!({"path": ""}),
            EffectKind::Echo => serde_json::json!({"delay": 120.0, "decay": 0.35}),
            EffectKind::Compressor => {
                serde_json::json!({"threshold": 0.3, "ratio": 4.0, "attack": 20.0, "release": 250.0})
            }
            EffectKind::Bass => serde_json::json!({"gain": 0.0, "frequency": 100.0}),
            EffectKind::Treble => serde_json::json!({"gain": 0.0, "frequency": 3000.0}),
            EffectKind::NoiseReduction => serde_json::json!({"amount": 12.0}),
            EffectKind::NoiseGate => {
                serde_json::json!({"threshold": 0.02, "attack": 12.0, "release": 120.0})
            }
            EffectKind::Deesser => serde_json::json!({"intensity": 0.45, "frequency": 6000.0}),
            EffectKind::VoiceEnhance => serde_json::json!({"amount": 0.6}),
            EffectKind::PitchShift => serde_json::json!({"semitones": 0.0}),
            EffectKind::Reverb => serde_json::json!({"room": 0.45, "wet": 0.3}),
            EffectKind::Chorus => serde_json::json!({"depth": 0.4, "speed": 0.6}),
            EffectKind::Flanger => serde_json::json!({"depth": 2.0, "speed": 0.5, "feedback": 35.0}),
            EffectKind::Tremolo => serde_json::json!({"frequency": 5.0, "depth": 0.5}),
            EffectKind::Vibrato => serde_json::json!({"frequency": 5.0, "depth": 0.4}),
            EffectKind::Distortion => serde_json::json!({"drive": 1.5, "threshold": 0.65}),
            EffectKind::ParametricEq => serde_json::json!({"frequency": 1000.0, "gain": 0.0, "width": 1.0}),
            EffectKind::StereoWidth => {
                serde_json::json!({"delay": 20.0, "feedback": 0.3, "crossfeed": 0.3, "drymix": 0.8})
            }
            EffectKind::VideoDenoise => serde_json::json!({"strength": 4.0}),
            EffectKind::Curves => {
                serde_json::json!({"shadows": 0.0, "midtones": 0.0, "highlights": 0.0})
            }
            EffectKind::ColorBalance => {
                serde_json::json!({"tone": "midtones", "red": 0.0, "green": 0.0, "blue": 0.0})
            }
            EffectKind::SelectiveColor => serde_json::json!({
                "range": "reds", "cyan": 0.0, "magenta": 0.0, "yellow": 0.0, "black": 0.0
            }),
            EffectKind::CornerPin => serde_json::json!({
                "x0": 0.0, "y0": 0.0, "x1": 1.0, "y1": 0.0,
                "x2": 0.0, "y2": 1.0, "x3": 1.0, "y3": 1.0
            }),
            EffectKind::ChromaticAberration => serde_json::json!({"horizontal": 2.0, "vertical": 0.0}),
            EffectKind::Mirror => serde_json::json!({"mode": "horizontal"}),
            EffectKind::LensDistortion => serde_json::json!({"k1": 0.0, "k2": 0.0}),
            EffectKind::SkinSmooth => {
                serde_json::json!({"radius": 1.6, "strength": 0.65, "threshold": 8.0})
            }
            EffectKind::Amplify => serde_json::json!({"radius": 2.0, "factor": 2.0}),
            EffectKind::CameraShake => serde_json::json!({"amount": 0.5}),
            EffectKind::Emboss => serde_json::json!({"amount": 1.0}),
            EffectKind::Scanlines => serde_json::json!({"amount": 0.4}),
            EffectKind::AudioEcho => serde_json::json!({"delay": 180.0, "decay": 0.4, "wet": 0.5}),
            EffectKind::Bitcrusher => serde_json::json!({"bits": 6.0}),
            EffectKind::EdgeDetect => serde_json::json!({"low": 0.1, "high": 0.4}),
            EffectKind::Posterize => serde_json::json!({"colors": 8.0}),
            EffectKind::ChromaKey => serde_json::json!({
                "color": "green", "similarity": 0.3, "blend": 0.1, "spill": 0.5
            }),
            _ => serde_json::json!({}),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EffectKind {
    Brightness,
    Contrast,
    Saturation,
    Gamma,
    Temperature,
    Tint,
    Blur,
    Sharpen,
    Grayscale,
    Sepia,
    Invert,
    HueRotate,
    Vignette,
    Noise,
    Pixelate,
    Stabilize,
    MotionBlur,
    MotionInterpolate,
    Echo,
    Compressor,
    Bass,
    Treble,
    LoudnessNormalize,
    NoiseReduction,
    NoiseGate,
    Deesser,
    VoiceEnhance,
    PitchShift,
    Reverb,
    Chorus,
    Flanger,
    Tremolo,
    Vibrato,
    Distortion,
    ParametricEq,
    AudioEcho,
    Bitcrusher,
    StereoWidth,
    ChannelMapping,
    Lut,
    Dehaze,
    DropShadow,
    CornerRadius,
    VideoDenoise,
    Curves,
    ColorBalance,
    SelectiveColor,
    CornerPin,
    ChromaticAberration,
    Mirror,
    LensDistortion,
    SkinSmooth,
    Amplify,
    CameraShake,
    Emboss,
    Scanlines,
    Glitch,
    Vhs,
    OldFilm,
    EdgeDetect,
    Posterize,
    FadeIn,
    FadeOut,
    ChromaKey,
    Levels,
    Vibrance,
    VocalRemoval,
    VocalIsolation,
    Deinterlace,
    LiftGammaGain,
    Stroke,
    Deflicker,
    Custom(String),
}

/// Whether a user-supplied custom FFmpeg filter can be spliced safely into
/// the single-chain position Cut reserves for it. This intentionally rejects
/// graph separators, stream labels, whitespace and quoting rather than trying
/// to support full filtergraph syntax inside a clip effect.
pub fn valid_custom_filter(filter: &str) -> bool {
    !filter.trim().is_empty()
        && filter.len() <= 300
        && filter.chars().all(|ch| {
            ch.is_ascii_graphic() && !matches!(ch, ';' | '[' | ']' | '\'' | '"' | '\\')
        })
}

impl EffectKind {
    pub fn all_video() -> Vec<EffectKind> {
        vec![
            EffectKind::Brightness,
            EffectKind::Contrast,
            EffectKind::Saturation,
            EffectKind::Gamma,
            EffectKind::Temperature,
            EffectKind::Tint,
            EffectKind::Blur,
            EffectKind::Sharpen,
            EffectKind::Grayscale,
            EffectKind::Sepia,
            EffectKind::Invert,
            EffectKind::HueRotate,
            EffectKind::Vignette,
            EffectKind::Noise,
            EffectKind::Pixelate,
            EffectKind::Stabilize,
            EffectKind::MotionBlur,
            EffectKind::VideoDenoise,
            EffectKind::Curves,
            EffectKind::ColorBalance,
            EffectKind::SelectiveColor,
            EffectKind::CornerPin,
            EffectKind::ChromaKey,
            EffectKind::ChromaticAberration,
            EffectKind::Mirror,
            EffectKind::Lut,
            EffectKind::Dehaze,
            EffectKind::DropShadow,
            EffectKind::CornerRadius,
            EffectKind::CameraShake,
            EffectKind::Deflicker,
            EffectKind::Deinterlace,
            EffectKind::EdgeDetect,
            EffectKind::Emboss,
            EffectKind::Glitch,
            EffectKind::LensDistortion,
            EffectKind::Levels,
            EffectKind::LiftGammaGain,
            EffectKind::OldFilm,
            EffectKind::Posterize,
            EffectKind::Scanlines,
            EffectKind::SkinSmooth,
            EffectKind::Stroke,
            EffectKind::Vhs,
            EffectKind::Vibrance,
        ]
    }

    pub fn all_audio() -> Vec<EffectKind> {
        vec![
            EffectKind::Echo,
            EffectKind::Compressor,
            EffectKind::Bass,
            EffectKind::Treble,
            EffectKind::LoudnessNormalize,
            EffectKind::NoiseReduction,
            EffectKind::NoiseGate,
            EffectKind::Deesser,
            EffectKind::VoiceEnhance,
            EffectKind::PitchShift,
            EffectKind::Reverb,
            EffectKind::Chorus,
            EffectKind::Flanger,
            EffectKind::Tremolo,
            EffectKind::Vibrato,
            EffectKind::Distortion,
            EffectKind::ParametricEq,
            EffectKind::AudioEcho,
            EffectKind::Bitcrusher,
            EffectKind::StereoWidth,
            EffectKind::ChannelMapping,
            EffectKind::Amplify,
            EffectKind::VocalRemoval,
            EffectKind::VocalIsolation,
        ]
    }

    pub fn name(&self) -> String {
        format!("{self:?}")
            .chars()
            .enumerate()
            .map(|(i, ch)| {
                if i > 0 && ch.is_uppercase() {
                    format!(" {ch}")
                } else {
                    ch.to_string()
                }
            })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
/// Animated values for one dot-separated property path
/// (e.g. `transform.scale`, `mask.width`, `effects.0.params.strength`),
/// each point carrying an easing curve.
/// Animated property envelope: ordered keyframes with per-segment
/// easing. Evaluation is monotonic in time — hold segments step at their
/// keyframe, bezier segments use the control points as velocity shaping
/// rather than spatial curves. Values are plain f64 regardless of the
/// property; the consumer interprets scale (opacity 0..1, rotation
/// degrees, position pixels).
pub struct KeyframeTrack {
    pub property: String,
    pub points: Vec<Keyframe>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Keyframe {
    pub time: Seconds,
    pub value: f64,
    pub easing: Easing,
    #[serde(default)]
    pub bezier: Option<[f64; 4]>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Bezier,
    Hold,
}

impl Clip {
    pub fn new_media(
        id: impl Into<String>,
        path: impl Into<String>,
        media_type: AssetType,
        timeline_start: Seconds,
        duration: Seconds,
    ) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            enabled: true,
            color: None,
            asset: AssetRef {
                path: path.into(),
                proxy_path: None,
                media_type,
            },
            text_content: None,
            text_style: None,
            timeline_start,
            duration,
            source_in: 0.0,
            speed: 1.0,
            maintain_pitch: true,
            reverse: false,
            loop_source: false,
            freeze_frame: None,
            optical_flow: false,
            fit_mode: FitMode::Fit,
            crop: Crop::default(),
            mask: None,
            transition_out: None,
            blend_mode: BlendMode::Normal,
            transform: Transform::default(),
            opacity: 1.0,
            volume: 1.0,
            pan: 0.0,
            effects: Vec::new(),
            keyframes: Vec::new(),
            group_id: None,
            id,
        }
    }

    pub fn new_text(
        id: impl Into<String>,
        text: impl Into<String>,
        timeline_start: Seconds,
        duration: Seconds,
    ) -> Self {
        let mut clip = Self::new_media(id, "", AssetType::Text, timeline_start, duration);
        clip.text_content = Some(text.into());
        clip
    }

    pub fn end(&self) -> Seconds {
        self.timeline_start + self.duration
    }

    pub fn source_duration(&self) -> Seconds {
        self.duration * self.speed
    }

    pub fn source_out(&self) -> Seconds {
        self.source_in + self.source_duration()
    }
}

impl Track {
    pub fn ordered_clips(&self) -> Vec<&Clip> {
        let mut clips: Vec<_> = self.clips.iter().collect();
        clips.sort_by(|a, b| {
            a.timeline_start
                .partial_cmp(&b.timeline_start)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.id.cmp(&b.id))
        });
        clips
    }

    pub fn clip_mut(&mut self, clip_id: &str) -> Option<&mut Clip> {
        self.clips.iter_mut().find(|clip| clip.id == clip_id)
    }
}

impl Project {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        width: u32,
        height: u32,
        frame_rate: f64,
    ) -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            id: id.into(),
            name: name.into(),
            canvas: Canvas {
                width,
                height,
                background: "black".into(),
            },
            frame_rate,
            master_volume: 1.0,
            master_keyframes: Vec::new(),
            markers: Vec::new(),
            cover_time: None,
            media_pool: Vec::new(),
            tracks: Vec::new(),
        }
    }

    pub fn track(&self, track_id: &str) -> Option<&Track> {
        self.tracks.iter().find(|track| track.id == track_id)
    }

    pub fn track_mut(&mut self, track_id: &str) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|track| track.id == track_id)
    }

    pub fn find_clip(&self, clip_id: &str) -> Option<(&Track, &Clip)> {
        self.tracks.iter().find_map(|track| {
            track
                .clips
                .iter()
                .find(|clip| clip.id == clip_id)
                .map(|clip| (track, clip))
        })
    }

    pub fn duration(&self) -> Seconds {
        self.tracks
            .iter()
            .flat_map(|track| track.clips.iter())
            .map(Clip::end)
            .fold(0.0, Seconds::max)
    }

    pub fn primary_video_track(&self) -> Option<&Track> {
        self.tracks.iter().find(|track| {
            track.kind == TrackKind::Video && track.visible && !track.clips.is_empty()
        })
    }

    pub fn validate(&self) -> Result<(), ValidationError> {
        self.validate_inner(true)
    }

    /// Validation for in-progress edits: an empty timeline is legal while
    /// the user is still assembling the project (importing media, adding
    /// tracks) — export paths use the strict `validate`.
    pub fn validate_for_edit(&self) -> Result<(), ValidationError> {
        self.validate_inner(false)
    }

    fn validate_inner(&self, require_clips: bool) -> Result<(), ValidationError> {
        if self.canvas.width == 0
            || self.canvas.height == 0
            || !self.canvas.width.is_multiple_of(2)
            || !self.canvas.height.is_multiple_of(2)
        {
            return Err(ValidationError::InvalidCanvas);
        }
        if !self.frame_rate.is_finite() || self.frame_rate <= 0.0 {
            return Err(ValidationError::InvalidFrameRate);
        }
        if require_clips && self.tracks.iter().all(|track| track.clips.is_empty()) {
            return Err(ValidationError::EmptyTimeline);
        }

        let mut ids = HashSet::new();
        if !ids.insert(self.id.clone()) {
            return Err(ValidationError::DuplicateId(self.id.clone()));
        }
        for marker in &self.markers {
            if !ids.insert(marker.id.clone()) {
                return Err(ValidationError::DuplicateId(marker.id.clone()));
            }
            if !marker.time.is_finite() || marker.time < 0.0 {
                return Err(ValidationError::InvalidClip {
                    id: marker.id.clone(),
                    reason: "marker time must be finite and non-negative",
                });
            }
        }
        for track in &self.tracks {
            if !ids.insert(track.id.clone()) {
                return Err(ValidationError::DuplicateId(track.id.clone()));
            }
            for clip in &track.clips {
                if !ids.insert(clip.id.clone()) {
                    return Err(ValidationError::DuplicateId(clip.id.clone()));
                }
                validate_clip(clip)?;
            }
            let ordered = track.ordered_clips();
            for (index, clip) in ordered.iter().enumerate() {
                if let Some(transition) = &clip.transition_out {
                    if transition.id.trim().is_empty() {
                        return Err(ValidationError::InvalidClip {
                            id: clip.id.clone(),
                            reason: "transition id must not be empty",
                        });
                    }
                    if !ids.insert(transition.id.clone()) {
                        return Err(ValidationError::DuplicateId(transition.id.clone()));
                    }
                    if !transition.duration.is_finite() || transition.duration <= 0.0 {
                        return Err(ValidationError::InvalidClip {
                            id: clip.id.clone(),
                            reason: "transition duration must be finite and positive",
                        });
                    }
                    let Some(next) = ordered.get(index + 1) else {
                        return Err(ValidationError::InvalidClip {
                            id: clip.id.clone(),
                            reason: "transition_out requires a following adjacent clip",
                        });
                    };
                    if (clip.end() - next.timeline_start).abs() > 0.000_001 {
                        return Err(ValidationError::InvalidClip {
                            id: clip.id.clone(),
                            reason: "transition_out requires adjacent clips without a gap",
                        });
                    }
                    if transition.duration > clip.duration.min(next.duration) {
                        return Err(ValidationError::InvalidClip {
                            id: clip.id.clone(),
                            reason: "transition duration must fit both adjacent clips",
                        });
                    }
                }
            }
            for pair in ordered.windows(2) {
                let first = pair[0];
                let second = pair[1];
                if first.end() > second.timeline_start + 1e-9 {
                    return Err(ValidationError::OverlappingClips {
                        track: track.id.clone(),
                        first: first.id.clone(),
                        second: second.id.clone(),
                    });
                }
            }
        }
        Ok(())
    }

    pub fn save_json(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let path = path.as_ref();
        // portable projects: assets inside the project directory tree are
        // written back as project-relative paths, so moving the folder as a
        // unit keeps every reference intact
        let mut portable = self.clone();
        if let Some(dir) = path.parent().and_then(|p| p.canonicalize().ok()) {
            portable.relativize_assets(&dir);
        }
        let data = serde_json::to_vec_pretty(&portable)
            .expect("project serialization is infallible for this model");
        if path.exists() {
            let backup = path.with_extension("json.bak");
            fs::copy(path, backup)?;
        }
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, data)?;
        fs::rename(temporary, path)
    }

    pub fn load_json(path: impl AsRef<Path>) -> Result<Self, Box<dyn std::error::Error>> {
        let path = path.as_ref();
        let data = fs::read(path)?;
        let mut project: Project = serde_json::from_slice(&data)?;
        if project.schema_version > CURRENT_SCHEMA_VERSION {
            return Err(format!(
                "project schema version {} is newer than supported version {CURRENT_SCHEMA_VERSION}",
                project.schema_version
            )
            .into());
        }
        project.schema_version = CURRENT_SCHEMA_VERSION;
        // portable projects: relative asset paths resolve against the project
        // file's directory, never the process cwd — a project opened from
        // anywhere finds its media
        if let Some(dir) = path.parent().and_then(|p| p.canonicalize().ok()) {
            project.absolutize_assets(&dir);
        }
        Ok(project)
    }

    fn absolutize_assets(&mut self, dir: &Path) {
        let resolve = |path: &mut String| {
            let p = Path::new(path.as_str());
            if !path.is_empty() && p.is_relative() {
                *path = dir.join(p).to_string_lossy().into_owned();
            }
        };
        for track in &mut self.tracks {
            for clip in &mut track.clips {
                resolve(&mut clip.asset.path);
                if let Some(proxy) = &mut clip.asset.proxy_path {
                    resolve(proxy);
                }
                if let Some(style) = &mut clip.text_style
                    && let Some(font_file) = &mut style.font_file
                {
                    resolve(font_file);
                }
            }
        }
        for asset in &mut self.media_pool {
            resolve(&mut asset.path);
            if let Some(proxy) = &mut asset.proxy_path {
                resolve(proxy);
            }
        }
    }

    fn relativize_assets(&mut self, dir: &Path) {
        let relativize = |path: &mut String| {
            let p = Path::new(path.as_str());
            if p.is_absolute()
                && let Ok(canonical) = p.canonicalize()
                    && let Ok(relative) = canonical.strip_prefix(dir) {
                        *path = relative.to_string_lossy().into_owned();
                    }
        };
        for track in &mut self.tracks {
            for clip in &mut track.clips {
                relativize(&mut clip.asset.path);
                if let Some(proxy) = &mut clip.asset.proxy_path {
                    relativize(proxy);
                }
                if let Some(style) = &mut clip.text_style
                    && let Some(font_file) = &mut style.font_file
                {
                    relativize(font_file);
                }
            }
        }
        for asset in &mut self.media_pool {
            relativize(&mut asset.path);
            if let Some(proxy) = &mut asset.proxy_path {
                relativize(proxy);
            }
        }
    }
}

fn validate_clip(clip: &Clip) -> Result<(), ValidationError> {
    let invalid = |reason| ValidationError::InvalidClip {
        id: clip.id.clone(),
        reason,
    };
    if !clip.timeline_start.is_finite() || clip.timeline_start < 0.0 {
        return Err(invalid("timeline_start must be finite and non-negative"));
    }
    if !clip.duration.is_finite() || clip.duration <= 0.0 {
        return Err(invalid("duration must be finite and positive"));
    }
    if !clip.source_in.is_finite() || clip.source_in < 0.0 {
        return Err(invalid("source_in must be finite and non-negative"));
    }
    if !clip.speed.is_finite() || clip.speed <= 0.0 {
        return Err(invalid("speed must be finite and positive"));
    }
    let crop_edges = [
        clip.crop.left,
        clip.crop.right,
        clip.crop.top,
        clip.crop.bottom,
    ];
    if crop_edges
        .iter()
        .any(|edge| !edge.is_finite() || *edge < 0.0 || *edge >= 1.0)
        || clip.crop.left + clip.crop.right >= 1.0
        || clip.crop.top + clip.crop.bottom >= 1.0
    {
        return Err(invalid("crop edges must keep positive source area"));
    }
    if let Some(mask) = &clip.mask {
        let values = [mask.x, mask.y, mask.width, mask.height, mask.feather];
        if values.iter().any(|value| !value.is_finite()) {
            return Err(invalid("mask values must be finite"));
        }
        if mask.width <= 0.0 || mask.height <= 0.0 || mask.width > 1.0 || mask.height > 1.0 {
            return Err(invalid("mask width and height must be in the 0..1 range"));
        }
        if mask.x < 0.0 || mask.y < 0.0 || mask.x + mask.width > 1.0 || mask.y + mask.height > 1.0 {
            return Err(invalid("mask rectangle must remain inside the clip"));
        }
        if !(0.0..=0.5).contains(&mask.feather) {
            return Err(invalid("mask feather must be between 0 and 0.5"));
        }
    }
    if !clip.opacity.is_finite() || !(0.0..=1.0).contains(&clip.opacity) {
        return Err(invalid("opacity must be between 0 and 1"));
    }
    if !clip.volume.is_finite() || !(0.0..=10.0).contains(&clip.volume) {
        return Err(invalid("volume must be between 0 and 10"));
    }
    if !clip.pan.is_finite() || !(-1.0..=1.0).contains(&clip.pan) {
        return Err(invalid("pan must be between -1 and 1"));
    }
    let transform_numbers = [
        clip.transform.x,
        clip.transform.y,
        clip.transform.scale_x,
        clip.transform.scale_y,
        clip.transform.rotation_degrees,
        clip.transform.anchor_x,
        clip.transform.anchor_y,
    ];
    if transform_numbers.iter().any(|value| !value.is_finite()) {
        return Err(invalid("transform values must be finite"));
    }
    for track in &clip.keyframes {
        if track.property.trim().is_empty() {
            return Err(invalid("keyframe property must not be empty"));
        }
        let mut previous_time = None;
        for point in &track.points {
            if !point.time.is_finite()
                || point.time < 0.0
                || point.time > clip.duration + 0.000_001
                || !point.value.is_finite()
            {
                return Err(invalid(
                    "keyframe time and value must be finite and in clip range",
                ));
            }
            if previous_time == Some(point.time) {
                return Err(invalid("duplicate keyframe times are not supported"));
            }
            previous_time = Some(point.time);
        }
    }
    if let Some(style) = &clip.text_style {
        if !style.font_size.is_finite() || style.font_size <= 0.0 {
            return Err(invalid("text font_size must be finite and positive"));
        }
        if !style.border_width.is_finite() || style.border_width < 0.0 {
            return Err(invalid("text border_width must be finite and non-negative"));
        }
        if !style.line_spacing.is_finite() {
            return Err(invalid("text line_spacing must be finite"));
        }
    }
    if clip.asset.media_type != AssetType::Generated
        && clip.asset.path.trim().is_empty()
        && clip.text_content.as_deref().unwrap_or("").trim().is_empty()
    {
        return Err(invalid("asset path or text content must not be empty"));
    }
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_defaults_include_editable_parameters() {
        let brightness = Effect::default_params(&EffectKind::Brightness);
        assert!(brightness.get("amount").is_some());
        let blur = Effect::default_params(&EffectKind::Blur);
        assert!(blur.get("sigma").is_some());
        let eq = Effect::default_params(&EffectKind::ParametricEq);
        assert!(eq.get("frequency").is_some());
    }
}
