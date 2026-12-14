//! rustcut — the editor core library.
//!
//! Everything the editor knows how to do lives here, independent of any
//! UI: the project model, undo/redo command engine, keyframe math,
//! FFmpeg export and preview pipelines, CPU and wgpu compositors,
//! audio mixing, tracking, captions, and interchange formats. The gpui
//! studio binary and the legacy research UI are thin shells over these
//! modules.

#![allow(clippy::field_reassign_with_default)] // builder-style export config is intentional
#![allow(clippy::too_many_arguments)] // filter-chain builders legitimately need the full parameter set // builder-style export config is intentional

pub mod animation;
pub mod audio;
pub mod audio_playback;
pub mod captions;
pub mod commands;
pub mod compositor;
pub mod edl;
pub mod fcpxml;
pub mod gpu;
pub mod graph;
pub mod lottie;
pub mod reframe;
pub mod media;
pub mod model;
pub mod multicam;
pub mod editing;
pub mod tracking;
pub mod otio;
pub mod render;

pub use commands::{Command, CommandEngine};
pub use model::{Clip, Project, Track, TrackKind};
