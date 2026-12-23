//! FFmpeg filter-graph generation for export and preview.
//!
//! The heart of the render pipeline: lowers the render graph into one
//! (often enormous) ffmpeg `-filter_complex` program. Everything is
//! expressed in filter-graph terms — xfade transitions with
//! handle-aware timing, overlay compositing with animated transforms
//! baked into `geq`/`overlay` expressions, mask coverage rasterized
//! once and looped when static, keyframed properties as time-conditional
//! expressions, adjustment layers, recursive compounds, audio mixing
//! with automation. Export runs this graph over segmented parallel
//! workers with a size-capped persistent cache; preview runs the same
//! graph as a persistent rawvideo stream the studio scrubs and plays
//! in realtime. Because both share this generator, what the editor
//! shows is what the export writes.

use crate::animation::{
    animated_property, ffmpeg_keyframed_expression, master_volume_filter, sample_keyframes,
};
use crate::model::{
    BlendMode, Clip, EffectKind, MaskKind, Project, Transition, TransitionKind, ValidationError,
};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::sync::{Mutex, mpsc};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("project validation failed: {0}")]
    Validation(#[from] ValidationError),
    #[error("no primary unmuted video track")]
    NoVideoTrack,
    #[error("invalid render input: {0}")]
    InvalidInput(String),
    #[error("ffmpeg executable not found or failed to start: {0}")]
    Spawn(std::io::Error),
    #[error("ffmpeg failed for {context}: {stderr}")]
    Ffmpeg { context: String, stderr: String },
    #[error("ffprobe failed for {path}: {stderr}")]
    Ffprobe { path: String, stderr: String },
    #[error("export cancelled")]
    Cancelled,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone)]
pub struct ExportReport {
    pub output: PathBuf,
    pub rendered_clips: usize,
    pub gap_segments: usize,
    pub duration_seconds: f64,
    /// true when the export copied encoded streams instead of re-encoding
    /// (passthrough eligibility matched) — lets the UI confirm the fast path
    /// actually fired instead of silently falling back
    pub stream_copied: bool,
}

#[derive(Debug)]
pub struct ExportProgress {
    total_units: AtomicUsize,
    completed_units: AtomicUsize,
    stage: Mutex<String>,
}

impl Default for ExportProgress {
    fn default() -> Self {
        Self {
            total_units: AtomicUsize::new(1),
            completed_units: AtomicUsize::new(0),
            stage: Mutex::new("preparing".into()),
        }
    }
}

impl ExportProgress {
    pub fn fraction(&self) -> f32 {
        let total = self.total_units.load(Ordering::Relaxed).max(1) as f32;
        (self.completed_units.load(Ordering::Relaxed) as f32 / total).clamp(0.0, 1.0)
    }

    pub fn stage(&self) -> String {
        self.stage
            .lock()
            .map(|stage| stage.clone())
            .unwrap_or_default()
    }

    fn set_total(&self, total: usize) {
        self.total_units.store(total.max(1), Ordering::Relaxed);
    }

    fn advance(&self, stage: impl Into<String>) {
        self.completed_units.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut current) = self.stage.lock() {
            *current = stage.into();
        }
    }

    fn set_stage(&self, stage: impl Into<String>) {
        if let Ok(mut current) = self.stage.lock() {
            *current = stage.into();
        }
    }
}

struct TimelineSegment {
    path: PathBuf,
    timeline_duration: f64,
    transition_out: Option<Transition>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExportConfig {
    pub video_codec: String,
    pub preset: String,
    pub crf: u8,
    pub audio_codec: String,
    pub audio_bitrate: String,
    pub pixel_format: String,
    pub color_space: String,
    pub export_start: Option<f64>,
    pub export_end: Option<f64>,
    pub preview_scale: f64,
    pub output_size: Option<(u32, u32)>,
    pub output_aspect: Option<(u32, u32)>,
    pub render_workers: usize,
    pub normalize_audio: bool,
    pub tone_map_hdr: bool,
    pub embed_subtitles: bool,
    pub watermark_text: Option<String>,
    pub output_fps: Option<f64>,
    /// LosslessCut-style passthrough: when the project is a single untouched
    /// clip, copy the encoded streams instead of re-encoding. Cutting is
    /// keyframe-accurate at best (ffmpeg snapseek), so this is opt-in.
    pub stream_copy: bool,
}

impl Default for ExportConfig {
    fn default() -> Self {
        Self {
            video_codec: "libx264".into(),
            preset: "veryfast".into(),
            crf: 20,
            audio_codec: "aac".into(),
            audio_bitrate: "160k".into(),
            pixel_format: "yuv420p".into(),
            color_space: "bt709".into(),
            export_start: None,
            export_end: None,
            preview_scale: 1.0,
            output_size: None,
            output_aspect: None,
            render_workers: std::thread::available_parallelism()
                .map(|parallelism| parallelism.get().clamp(2, 8))
                .unwrap_or(2),
            normalize_audio: false,
            tone_map_hdr: true,
            embed_subtitles: false,
            watermark_text: None,
            output_fps: None,
            stream_copy: false,
        }
    }
}


/// Freeze-frame expansion: a clip with freeze_frame set renders as a still
/// image captured at that clip-local time, so we rewrite it into an image
/// clip up front and let every downstream path (primary, overlay, composite,
/// preview) treat it with the machinery images already have. Frozen clips
/// are silent, matching CapCut where freeze produces a mute still segment.
fn expand_freeze_frames(project: &Project) -> Project {
    let needs_expansion = project
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter())
        .any(|clip| clip.freeze_frame.is_some() && matches!(clip.asset.media_type, crate::model::AssetType::Video));
    if !needs_expansion {
        return project.clone();
    }
    let mut project = project.clone();
    let cache = std::env::temp_dir().join("rustcut-freeze-cache");
    let _ = fs::create_dir_all(&cache);
    for track in project.tracks.iter_mut() {
        for clip in track.clips.iter_mut() {
            let Some(freeze) = clip.freeze_frame else {
                continue;
            };
            if !matches!(clip.asset.media_type, crate::model::AssetType::Video) {
                continue;
            }
            let source_time = clip.source_in + freeze * clip.speed;
            let frame_path = cache.join(format!(
                "freeze-{:016x}.png",
                stable_hash_bytes(
                    format!("{}|{source_time}", clip.asset.path).as_bytes(),
                    0xbeef_1234_5678_9abc
                )
            ));
            if !frame_path.exists() {
                let extracted = Command::new("ffmpeg")
                    .args(["-hide_banner", "-loglevel", "error", "-y", "-ss"])
                    .arg(format_number(source_time))
                    .arg("-i")
                    .arg(&clip.asset.path)
                    .args(["-frames:v", "1"])
                    .arg(&frame_path)
                    .output();
                match extracted {
                    Ok(output) if output.status.success() && frame_path.exists() => {}
                    _ => continue,
                }
            }
            clip.asset.media_type = crate::model::AssetType::Image;
            clip.asset.path = frame_path.to_string_lossy().into_owned();
            clip.source_in = 0.0;
            clip.speed = 1.0;
            clip.reverse = false;
            clip.freeze_frame = None;
            clip.volume = 0.0;
        }
    }
    project
}

pub fn export_project(
    project: &Project,
    output: impl AsRef<Path>,
) -> Result<ExportReport, ExportError> {
    export_project_with_config(project, output, &ExportConfig::default())
}

pub fn export_project_with_config(
    project: &Project,
    output: impl AsRef<Path>,
    config: &ExportConfig,
) -> Result<ExportReport, ExportError> {
    let expanded;
    let project = if project
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter())
        .any(|clip| clip.freeze_frame.is_some())
    {
        expanded = expand_freeze_frames(project);
        &expanded
    } else {
        project
    };
    if is_audio_only_output(output.as_ref()) {
        return export_audio_only(project, output.as_ref(), config);
    }
    export_project_with_depth(project, output, config, 0, None, None)
}

fn is_audio_only_output(output: &Path) -> bool {
    output
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "wav" | "mp3" | "m4a" | "aac" | "ogg" | "oga" | "flac"
            )
        })
}

fn audio_codec_for_container(extension: &str, config: &ExportConfig) -> Vec<String> {
    match extension.to_ascii_lowercase().as_str() {
        "wav" => vec!["-c:a".into(), "pcm_s16le".into()],
        "mp3" => vec!["-c:a".into(), "libmp3lame".into(), "-b:a".into(), config.audio_bitrate.clone()],
        "ogg" | "oga" => vec!["-c:a".into(), "libvorbis".into(), "-b:a".into(), config.audio_bitrate.clone()],
        "flac" => vec!["-c:a".into(), "flac".into()],
        _ => vec!["-c:a".into(), "aac".into(), "-b:a".into(), config.audio_bitrate.clone()],
    }
}

/// Audio-only export — the same mix pipeline the video export uses, encoded
/// straight into the audio container without touching the video graph.
fn export_audio_only(
    project: &Project,
    output: &Path,
    config: &ExportConfig,
) -> Result<ExportReport, ExportError> {
    project.validate()?;
    let duration = project.duration();
    if duration <= 0.0 {
        return Err(ExportError::InvalidInput(
            "audio export requires a non-empty timeline".into(),
        ));
    }
    let start = config.export_start.unwrap_or(0.0).clamp(0.0, duration);
    let end = config.export_end.unwrap_or(duration).clamp(start, duration);
    let export_duration = end - start;
    if export_duration <= 0.000_001 {
        return Err(ExportError::InvalidInput(
            "export range must have positive duration".into(),
        ));
    }
    let rendered_clips = project
        .tracks
        .iter()
        .filter(|track| !track.muted && (track.solo || !project.tracks.iter().any(|t| t.solo)))
        .flat_map(|track| track.clips.iter())
        .filter(|clip| clip.enabled)
        .count();
    let cache_dir = output
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(".rustcut-audio-export-cache");
    let mix = crate::audio::render_audio_mix(project, &cache_dir)
        .map_err(|error| ExportError::InvalidInput(format!("audio mix failed: {error}")))?;
    let extension = output
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("wav");
    let mut args = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
    ];
    if start > 0.000_001 {
        args.extend(["-ss".into(), format_number(start)]);
    }
    args.extend([
        "-i".into(),
        mix.to_string_lossy().into_owned(),
        "-t".into(),
        format_number(export_duration),
    ]);
    args.extend(audio_codec_for_container(extension, config));
    args.push(output.to_string_lossy().into_owned());
    run_ffmpeg(&args, "audio export")?;
    let _ = fs::remove_dir_all(&cache_dir);
    Ok(ExportReport {
        output: output.to_path_buf(),
        rendered_clips,
        stream_copied: false,
        gap_segments: 0,
        duration_seconds: export_duration,
    })
}

pub fn export_gif_with_config(
    project: &Project,
    output: impl AsRef<Path>,
    config: &ExportConfig,
) -> Result<ExportReport, ExportError> {
    export_gif_with_config_cancelled(
        project,
        output,
        config,
        Arc::new(AtomicBool::new(false)),
        Arc::new(ExportProgress::default()),
    )
}

fn is_gif_output(output: &Path) -> bool {
    output
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("gif"))
}

fn export_gif_with_config_cancelled(
    project: &Project,
    output: impl AsRef<Path>,
    config: &ExportConfig,
    cancelled: Arc<AtomicBool>,
    progress: Arc<ExportProgress>,
) -> Result<ExportReport, ExportError> {
    let output = output.as_ref().to_path_buf();
    let mut temporary_name = output
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("export.gif"))
        .to_os_string();
    temporary_name.push(format!(".intermediate-{}.mp4", std::process::id()));
    let temporary = output.with_file_name(temporary_name);
    let mut video_config = config.clone();
    video_config.video_codec = "libx264".into();
    video_config.pixel_format = "yuv420p".into();
    video_config.color_space = "bt709".into();
    video_config.audio_codec = "aac".into();
    video_config.audio_bitrate = "128k".into();
    let mut report = match export_project_with_config_cancelled(
        project,
        &temporary,
        &video_config,
        cancelled,
        progress,
    ) {
        Ok(report) => report,
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
    };
    let fps = project.frame_rate.clamp(5.0, 20.0);
    let filter = format!(
        "[0:v]fps={},split[gifsource][gifpalette];[gifpalette]palettegen=stats_mode=diff[palette];[gifsource][palette]paletteuse=dither=bayer:bayer_scale=4[gifout]",
        format_number(fps)
    );
    let args = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-i".into(),
        temporary.to_string_lossy().into_owned(),
        "-filter_complex".into(),
        filter,
        "-map".into(),
        "[gifout]".into(),
        "-loop".into(),
        "0".into(),
        output.to_string_lossy().into_owned(),
    ];
    let result = run_ffmpeg(&args, "GIF palette conversion");
    let _ = fs::remove_file(&temporary);
    result?;
    report.output = output;
    Ok(report)
}

pub fn export_project_with_config_cancelled(
    project: &Project,
    output: impl AsRef<Path>,
    config: &ExportConfig,
    cancelled: Arc<AtomicBool>,
    progress: Arc<ExportProgress>,
) -> Result<ExportReport, ExportError> {
    if is_audio_only_output(output.as_ref()) {
        return export_audio_only(project, output.as_ref(), config);
    }
    if is_gif_output(output.as_ref()) {
        // GIF needs a palette-generation pass. Routing through the generic
        // ffmpeg path produces a poor single-pass animation and can reject
        // audio streams, while this path shares the normal intermediate
        // renderer and its cancellation/progress reporting.
        return export_gif_with_config_cancelled(project, output, config, cancelled, progress);
    }
    export_project_with_depth(project, output, config, 0, Some(cancelled), Some(progress))
}

pub fn export_project_gpu_with_config(
    project: &Project,
    output: impl AsRef<Path>,
    config: &ExportConfig,
) -> Result<ExportReport, ExportError> {
    export_project_gpu_with_config_cancelled(project, output, config, None, None)
}

pub fn export_project_gpu_with_config_cancelled(
    project: &Project,
    output: impl AsRef<Path>,
    config: &ExportConfig,
    cancelled: Option<Arc<AtomicBool>>,
    progress: Option<Arc<ExportProgress>>,
) -> Result<ExportReport, ExportError> {
    project.validate()?;
    preflight_hardware_encoder(config)?;
    if project.tracks.iter().any(|track| {
        track
            .clips
            .iter()
            .any(|clip| clip.enabled && clip.optical_flow && clip.speed < 1.0)
    }) {
        eprintln!(
            "warning: GPU export does not apply optical-flow interpolation; slow-motion clips use plain frame retiming"
        );
    }
    let output = output.as_ref().to_path_buf();
    let duration = project.duration();
    if duration <= 0.0 {
        return Err(ExportError::InvalidInput(
            "GPU export requires a non-empty timeline".into(),
        ));
    }
    let start = config.export_start.unwrap_or(0.0).clamp(0.0, duration);
    let end = config.export_end.unwrap_or(duration).clamp(start, duration);
    let export_duration = end - start;
    if export_duration <= 0.000_001 {
        return Err(ExportError::InvalidInput(
            "GPU export range must have positive duration".into(),
        ));
    }
    let width = project.canvas.width.max(2);
    let height = project.canvas.height.max(2);
    let frame_rate = project.frame_rate.max(1.0);
    let frames = (export_duration * frame_rate).ceil().max(1.0) as u64;
    if let Some(progress) = &progress {
        progress.set_total(frames as usize);
    }
    let cache_dir = output
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(".rustcut-gpu-audio-cache");
    let audio = crate::audio::render_audio_mix(project, &cache_dir)
        .map_err(|error| ExportError::InvalidInput(format!("audio mix failed: {error}")))?;

    let mut args = vec![
        "-hide_banner".into(),
        "-y".into(),
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "rgba".into(),
        "-s".into(),
        format!("{width}x{height}"),
        "-r".into(),
        format_number(frame_rate),
        "-i".into(),
        "pipe:0".into(),
    ];
    if start > 0.000_001 {
        args.extend(["-ss".into(), format_number(start)]);
    }
    args.extend([
        "-i".into(),
        audio.to_string_lossy().into_owned(),
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        "1:a:0".into(),
        "-t".into(),
        format_number(export_duration),
        "-c:v".into(),
        config.video_codec.clone(),
        "-vf".into(),
        final_video_filter(config),
        "-pix_fmt".into(),
        config.pixel_format.clone(),
        "-c:a".into(),
        config.audio_codec.clone(),
        "-b:a".into(),
        config.audio_bitrate.clone(),
    ]);
    args.extend(["-movflags".into(), "+faststart".into()]);
    args.extend(video_quality_args(config));
    push_color_metadata(&mut args, config);
    args.push(output.to_string_lossy().into_owned());

    if std::env::var_os("RUSTCUT_FFMPEG_TRACE").is_some() {
        eprintln!("ffmpeg[preview]: {}", args.join(" "));
    }
    let mut child = Command::new("ffmpeg")
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(ExportError::Spawn)?;
    let mut stderr_pipe = child.stderr.take();
    let stderr_reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(pipe) = stderr_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    });
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| ExportError::InvalidInput("failed to open ffmpeg raw-video stdin".into()))?;
    let mut write_error = None;
    let mut cancelled_during_render = false;
    let workers = config.render_workers.clamp(1, 8).min(frames as usize);
    let stop_workers = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let (sender, receiver) =
            mpsc::sync_channel::<(u64, Result<crate::gpu::GpuPreviewFrame, String>)>(workers * 2);
        for worker in 0..workers {
            let sender = sender.clone();
            let project = project.clone();
            let cancelled = cancelled.clone();
            let stop_workers = &stop_workers;
            scope.spawn(move || {
                let chunk_size = frames.div_ceil(workers as u64);
                let first_frame = worker as u64 * chunk_size;
                let last_frame = (first_frame + chunk_size).min(frames);
                for frame_index in first_frame..last_frame {
                    if stop_workers.load(Ordering::Relaxed) || export_cancelled(cancelled.as_ref())
                    {
                        break;
                    }
                    let time = start + (frame_index as f64 + 0.5) / frame_rate;
                    let result = crate::gpu::render_project_gpu_preview(&project, time, 1.0);
                    if sender.send((frame_index, result)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);
        let mut pending = std::collections::BTreeMap::new();
        let mut next_frame = 0u64;
        while next_frame < frames {
            if export_cancelled(cancelled.as_ref()) {
                cancelled_during_render = true;
                stop_workers.store(true, Ordering::Relaxed);
                break;
            }
            let Ok((frame_index, result)) = receiver.recv() else {
                break;
            };
            pending.insert(frame_index, result);
            while let Some(result) = pending.remove(&next_frame) {
                let frame = match result {
                    Ok(frame) => frame,
                    Err(error) => {
                        write_error = Some(std::io::Error::other(error));
                        break;
                    }
                };
                if frame.width != width || frame.height != height {
                    write_error = Some(std::io::Error::other(
                        "GPU compositor returned unexpected frame dimensions",
                    ));
                    break;
                }
                if let Err(error) = stdin.write_all(&frame.rgba) {
                    write_error = Some(error);
                    break;
                }
                next_frame += 1;
                if let Some(progress) = &progress {
                    progress.advance(format!("GPU compositing frame {next_frame}/{frames}"));
                }
            }
            if write_error.is_some() {
                stop_workers.store(true, Ordering::Relaxed);
                break;
            }
        }
    });
    drop(stdin);
    if cancelled_during_render {
        let _ = child.kill();
    }
    let status = child.wait().map_err(ExportError::Spawn)?;
    if cancelled_during_render {
        return Err(ExportError::Cancelled);
    }
    let stderr = stderr_reader
        .join()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    if !status.success() {
        return Err(ExportError::Ffmpeg {
            context: "GPU frame export".into(),
            stderr: tail(&stderr, 4000),
        });
    }
    if let Some(error) = write_error {
        return Err(ExportError::InvalidInput(format!(
            "failed writing GPU frames to ffmpeg: {error}"
        )));
    }
    embed_marker_chapters(project, &output, config)
        .and_then(|_| apply_master_volume_export(project, &output, config))
        .and_then(|_| apply_two_pass_loudness_export(&output, config))
        .and_then(|_| embed_caption_subtitles(project, &output, config))?;
    Ok(ExportReport {
        output,
        stream_copied: false,
        rendered_clips: project
            .tracks
            .iter()
            .flat_map(|track| track.clips.iter())
            .filter(|clip| clip.enabled)
            .count(),
        gap_segments: 0,
        duration_seconds: export_duration,
    })
}

fn export_cancelled(cancelled: Option<&Arc<AtomicBool>>) -> bool {
    cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn preflight_media_bounds(project: &Project) -> Result<(), ExportError> {
    let mut probed = std::collections::HashMap::new();
    for track in &project.tracks {
        for clip in &track.clips {
            if !clip.enabled
                || !matches!(
                    clip.asset.media_type,
                    crate::model::AssetType::Video | crate::model::AssetType::Audio
                )
            {
                continue;
            }
            let path = clip.asset.path.clone();
            if path.is_empty() || !std::path::Path::new(&path).exists() {
                return Err(ExportError::InvalidInput(format!(
                    "clip {} references missing media: {path}",
                    clip.id
                )));
            }
            let duration = probed.entry(path.clone()).or_insert_with(|| {
                crate::media::probe_media(&path)
                    .ok()
                    .map(|info| info.duration)
            });
            if let Some(media_duration) = duration {
                let epsilon = 0.05;
                if clip.source_in >= *media_duration + epsilon {
                    return Err(ExportError::InvalidInput(format!(
                        "clip {} starts at {:.2}s but media is only {:.2}s long",
                        clip.id, clip.source_in, media_duration
                    )));
                }
                if !clip.reverse && !clip.loop_source {
                    let consumed = if speed_ramp_track(clip).is_some() {
                        crate::animation::speed_ramp_source_offset(clip, clip.duration)
                    } else {
                        clip.duration * clip.speed.max(0.000_001)
                    };
                    let required_end = clip.source_in + consumed;
                    if required_end >= *media_duration + epsilon + 0.5 {
                        return Err(ExportError::InvalidInput(format!(
                            "clip {} needs media until {:.2}s but media is only {:.2}s long",
                            clip.id, required_end, media_duration
                        )));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Containers constrain which video codecs they can carry. WebM only
/// accepts VP8/VP9/AV1, so a default (or mistaken) codec selection is
/// upgraded instead of failing inside ffmpeg's header writer.
pub fn compatible_video_codec(output: &Path, video_codec: &str) -> String {
    let extension = output
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let codec = video_codec.to_ascii_lowercase();
    if extension == "webm"
        && !codec.contains("vpx")
        && !codec.contains("vp8")
        && !codec.contains("vp9")
        && !codec.contains("av1")
    {
        return "libvpx-vp9".into();
    }
    video_codec.to_string()
}

pub fn compatible_audio_codec(video_codec: &str, audio_codec: &str) -> String {
    let video = video_codec.to_ascii_lowercase();
    if (video.contains("vpx")
        || video.contains("vp8")
        || video.contains("vp9")
        || video.contains("av1"))
        && !matches!(audio_codec, "libopus" | "libvorbis" | "opus" | "vorbis")
    {
        return "libopus".into();
    }
    if video.contains("prores") && audio_codec == "aac" {
        return "pcm_s16le".into();
    }
    audio_codec.to_string()
}


/// A project qualifies for stream-copy passthrough only when the export would
/// be a plain trimmed cut of one source file: a single enabled video clip,
/// nothing else audible or visible anywhere, and no processing of any kind
/// on the clip itself. Anything beyond that silently needs the real pipeline.
fn stream_copy_clip(project: &Project) -> Option<&Clip> {
    use crate::model::TrackKind;
    let mut video_clips = project
        .tracks
        .iter()
        .filter(|track| track.kind == TrackKind::Video)
        .flat_map(|track| track.clips.iter())
        .filter(|clip| clip.enabled);
    let clip = video_clips.next()?;
    if video_clips.next().is_some() {
        return None;
    }
    // any content on non-video tracks (audio, titles as overlay text live on
    // their own track kinds) disqualifies passthrough
    let extra_content = project.tracks.iter().any(|track| {
        track.kind != TrackKind::Video && track.clips.iter().any(|clip| clip.enabled)
    });
    if extra_content {
        return None;
    }
    let untouchable = clip.speed == 1.0
        && !clip.reverse
        && !clip.loop_source
        && clip.freeze_frame.is_none()
        && !clip.optical_flow
        && clip.crop == crate::model::Crop::default()
        && clip.mask.is_none()
        && clip.transition_out.is_none()
        && clip.blend_mode == crate::model::BlendMode::default()
        && clip.transform == crate::model::Transform::default()
        && clip.opacity == 1.0
        && clip.volume == 1.0
        && clip.pan == 0.0
        && clip.effects.is_empty()
        && clip.keyframes.is_empty()
        && clip.text_content.is_none();
    if untouchable { Some(clip) } else { None }
}

fn export_stream_copy(
    clip: &Clip,
    output: &Path,
) -> Result<ExportReport, ExportError> {
    let input = std::path::PathBuf::from(&clip.asset.path);
    if !input.exists() {
        return Err(ExportError::InvalidInput(format!(
            "stream-copy source missing: {}",
            clip.asset.path
        )));
    }
    // -ss before -i seeks by keyframe and is fast; -t caps the duration.
    // avoid_negative_ts shifts timestamps so players do not choke on the
    // negative offsets keyframe seeking produces.
    let run = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-ss",
            &format!("{:.6}", clip.source_in),
            "-t",
            &format!("{:.6}", clip.duration),
            "-i",
        ])
        .arg(&input)
        .args(["-c", "copy", "-avoid_negative_ts", "make_zero"])
        .arg(output)
        .output();
    match run {
        Ok(result) if result.status.success() && output.exists() => Ok(ExportReport {
            output: output.to_path_buf(),
            rendered_clips: 1,
            gap_segments: 0,
            duration_seconds: clip.duration,
            stream_copied: true,
        }),
        Ok(result) => Err(ExportError::Ffmpeg {
            context: "stream-copy".into(),
            stderr: String::from_utf8_lossy(&result.stderr)
                .lines()
                .last()
                .unwrap_or("")
                .to_string(),
        }),
        Err(error) => Err(ExportError::Spawn(error)),
    }
}

fn export_project_with_depth(
    project: &Project,
    output: impl AsRef<Path>,
    config: &ExportConfig,
    depth: usize,
    cancelled: Option<Arc<AtomicBool>>,
    progress: Option<Arc<ExportProgress>>,
) -> Result<ExportReport, ExportError> {
    if export_cancelled(cancelled.as_ref()) {
        return Err(ExportError::Cancelled);
    }
    let expanded;
    let project = if project
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter())
        .any(|clip| clip.freeze_frame.is_some())
    {
        expanded = expand_freeze_frames(project);
        &expanded
    } else {
        project
    };
    project.validate()?;
    preflight_hardware_encoder(config)?;
    preflight_media_bounds(project)?;
    if config.stream_copy && config.export_start.is_none() && config.export_end.is_none()
        && let Some(clip) = stream_copy_clip(project) {
            return export_stream_copy(clip, output.as_ref());
        }
    let adjusted_video = compatible_video_codec(output.as_ref(), &config.video_codec);
    let adjusted_audio = compatible_audio_codec(&adjusted_video, &config.audio_codec);
    let adjusted;
    let config = if adjusted_video != config.video_codec || adjusted_audio != config.audio_codec {
        adjusted = ExportConfig {
            video_codec: adjusted_video,
            audio_codec: adjusted_audio,
            ..config.clone()
        };
        &adjusted
    } else {
        config
    };
    let output = output.as_ref().to_path_buf();
    // Track volume/mute/solo must be applied to the compound-prepared clips,
    // not the pre-preparation copies: the preparation step re-fetches clips
    // from the prepared project and would discard any earlier mutation.
    let apply_track_audio =
        |track: &crate::model::Track, clip: &mut Clip| {
            let solo_active = project.tracks.iter().any(|track| track.solo);
            let audible = !track.muted && (!solo_active || track.solo);
            if let Some(automation) = track.volume_keyframes.iter().find(|keyframes| {
                keyframes.property == "track.volume" && !keyframes.points.is_empty()
            }) {
                if !clip
                    .keyframes
                    .iter()
                    .any(|existing| existing.property == "track.volume")
                {
                    clip.keyframes.push(automation.clone());
                }
                clip.volume *= if audible { 1.0 } else { 0.0 };
            } else {
                clip.volume *= if audible { track.volume } else { 0.0 };
            }
        };
    let primary_track_id = project.primary_video_track().map(|track| track.id.clone());
    let mut clips: Vec<Clip> = project
        .primary_video_track()
        .map(|track| {
            track
                .ordered_clips()
                .into_iter()
                .filter(|clip| clip.enabled)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    clips.sort_by(|a, b| a.timeline_start.partial_cmp(&b.timeline_start).unwrap());

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let work = output
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(
            ".rustcut-work-{}-{depth}-{unique}",
            std::process::id()
        ));
    if work.exists() {
        fs::remove_dir_all(&work)?;
    }
    fs::create_dir_all(&work)?;
    let work = fs::canonicalize(&work)?;

    let mut prepared_project = project.clone();
    prepare_compound_clips(
        &mut prepared_project,
        &work,
        config,
        depth,
        cancelled.clone(),
    )?;
    let mut prepared_clips: Vec<Clip> = clips
        .iter()
        .filter_map(|clip| {
            prepared_project
                .find_clip(&clip.id)
                .map(|(_, prepared)| prepared.clone())
        })
        .collect();
    if let Some(track) = primary_track_id.as_deref().and_then(|track_id| {
        prepared_project
            .tracks
            .iter()
            .find(|track| track.id == track_id)
            .cloned()
    }) {
        for clip in &mut prepared_clips {
            apply_track_audio(&track, clip);
        }
    }
    let result = export_inner(
        &prepared_project,
        &prepared_clips,
        &work,
        &output,
        config,
        cancelled,
        progress,
    );
    let result = if result.is_ok() && depth == 0 {
        embed_marker_chapters(project, &output, config)
            .and_then(|_| apply_master_volume_export(project, &output, config))
            .and_then(|_| apply_two_pass_loudness_export(&output, config))
            .and_then(|_| embed_caption_subtitles(project, &output, config))
            .and(result)
    } else {
        result
    };
    let _ = fs::remove_dir_all(&work);
    if matches!(&result, Err(ExportError::Cancelled)) {
        let _ = fs::remove_file(&output);
    }
    result
}

fn preflight_hardware_encoder(config: &ExportConfig) -> Result<(), ExportError> {
    if !config.video_codec.contains("nvenc") {
        return Ok(());
    }
    let output = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=64x64:d=0.1:r=1",
            "-frames:v",
            "1",
            "-c:v",
            &config.video_codec,
            "-f",
            "null",
            "-",
        ])
        .output()
        .map_err(ExportError::Spawn)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(ExportError::InvalidInput(format!(
            "hardware encoder {} is unavailable or no compatible NVIDIA device is initialized: {}",
            config.video_codec,
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

fn stable_hash_bytes(bytes: &[u8], seed: u64) -> u64 {
    let mut hash = seed ^ 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

// Bump whenever render-chain semantics change so stale cached segments are not reused.
const CACHE_SCHEMA_VERSION: u32 = 20;

fn clip_segment_cache_path(
    cache_dir: &Path,
    project: &Project,
    clip: &Clip,
    config: &ExportConfig,
    pre_extension: f64,
    post_extension: f64,
) -> PathBuf {
    let mut hash = 0x1234_5678_9abc_def0;
    hash = stable_hash_bytes(CACHE_SCHEMA_VERSION.to_string().as_bytes(), hash);
    if let Ok(json) = serde_json::to_vec(clip) {
        hash = stable_hash_bytes(&json, hash);
    }
    for value in [
        project.canvas.width.to_string(),
        project.canvas.height.to_string(),
        project.frame_rate.to_string(),
        project.canvas.background.clone(),
        config.video_codec.clone(),
        config.preset.clone(),
        config.crf.to_string(),
        config.audio_codec.clone(),
        config.audio_bitrate.clone(),
        config.pixel_format.clone(),
        config.color_space.clone(),
        config.preview_scale.to_string(),
        config
            .output_size
            .map(|(width, height)| format!("{width}x{height}"))
            .unwrap_or_else(|| "canvas".into()),
        config
            .output_aspect
            .map(|(width, height)| format!("{width}:{height}"))
            .unwrap_or_else(|| "source".into()),
        config.normalize_audio.to_string(),
        config.tone_map_hdr.to_string(),
        config.embed_subtitles.to_string(),
        config.watermark_text.clone().unwrap_or_default(),
        pre_extension.to_string(),
        post_extension.to_string(),
    ] {
        hash = stable_hash_bytes(value.as_bytes(), hash);
    }
    if let Ok(metadata) = fs::metadata(&clip.asset.path) {
        hash = stable_hash_bytes(metadata.len().to_string().as_bytes(), hash);
        if let Ok(modified) = metadata.modified()
            && let Ok(duration) = modified.duration_since(std::time::UNIX_EPOCH)
        {
            hash = stable_hash_bytes(duration.as_nanos().to_string().as_bytes(), hash);
        }
    }
    cache_dir.join(format!("segment-{hash:016x}.mkv"))
}

fn gap_cache_path(
    cache_dir: &Path,
    project: &Project,
    duration: f64,
    config: &ExportConfig,
) -> PathBuf {
    let key = format!(
        "gap:{}x{}:{}:{}:{}:{}:{}",
        project.canvas.width,
        project.canvas.height,
        project.frame_rate,
        project.canvas.background,
        duration,
        config.video_codec,
        config.pixel_format
    );
    cache_dir.join(format!(
        "gap-{:016x}.mkv",
        stable_hash_bytes(key.as_bytes(), 0)
    ))
}

fn cache_file_valid(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.len() > 0)
}

fn render_cached_segment(
    cache_path: &Path,
    render: impl FnOnce(&Path) -> Result<(), ExportError>,
) -> Result<(), ExportError> {
    if cache_file_valid(cache_path) {
        return Ok(());
    }
    let temporary = cache_path.with_extension(format!(
        "tmp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    let result = render(&temporary);
    if result.is_ok() && cache_file_valid(&temporary) {
        if cache_path.exists() {
            let _ = fs::remove_file(cache_path);
        }
        fs::rename(&temporary, cache_path)?;
    } else {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// The export driver. Pipeline order, each stage transforming ffmpeg
/// args or intermediate files: (1) freeze-frame expansion, (2) stream-copy
/// eligibility probe — one untouched clip exports without re-encoding,
/// (3) cached per-segment rendering so unchanged clips never re-render
/// across exports, (4) concatenation or the full filter program for
/// everything else, (5) audio mixing with per-track ducking and effects,
/// (6) chapters/subtitles/color metadata muxing. Cancellation is polled
/// between stages and inside ffmpeg itself via SIGKILL on the child.
fn export_inner(
    project: &Project,
    clips: &[Clip],
    work: &Path,
    output: &Path,
    config: &ExportConfig,
    cancelled: Option<Arc<AtomicBool>>,
    progress: Option<Arc<ExportProgress>>,
) -> Result<ExportReport, ExportError> {
    if let Some(progress) = &progress {
        progress.set_total(clips.len() + 1);
        progress.set_stage("rendering timeline");
    }
    enum SegmentRenderJob<'a> {
        Gap {
            duration: f64,
        },
        Clip {
            clip: &'a Clip,
            pre_extension: f64,
            post_extension: f64,
        },
        SharedCacheReference,
    }

    struct SegmentJob<'a> {
        path: PathBuf,
        timeline_duration: f64,
        transition_out: Option<crate::model::Transition>,
        render_job: SegmentRenderJob<'a>,
    }

    let mut jobs = Vec::new();
    let mut cursor = 0.0;
    let mut gap_segments = 0usize;
    let mut seen_cache_paths = std::collections::HashSet::new();
    let cache_dir = output
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(".rustcut-render-cache");
    fs::create_dir_all(&cache_dir)?;
    // The concat demuxer resolves relative segment paths against the concat
    // file location, so cache paths must be absolute regardless of how the
    // output path was spelled.
    let cache_dir = fs::canonicalize(&cache_dir)?;

    // Audio-only projects have no primary video clips: synthesize a single
    // gap spanning the whole project so the export renders as black canvas
    // with the full audio mix instead of failing.
    if clips.is_empty() {
        let gap_duration = project.duration();
        if gap_duration <= 0.000_001 {
            return Err(ExportError::InvalidInput(
                "export requires at least one clip".into(),
            ));
        }
        let gap_path = gap_cache_path(&cache_dir, project, gap_duration, config);
        jobs.push(SegmentJob {
            path: gap_path,
            timeline_duration: gap_duration,
            transition_out: None,
            render_job: SegmentRenderJob::Gap {
                duration: gap_duration,
            },
        });
        gap_segments += 1;
    }

    for (clip_index, clip) in clips.iter().enumerate() {
        if clip.timeline_start > cursor + 0.000_001 {
            let gap_duration = clip.timeline_start - cursor;
            let gap_path = gap_cache_path(&cache_dir, project, gap_duration, config);
            let render_job = if seen_cache_paths.insert(gap_path.clone()) {
                SegmentRenderJob::Gap {
                    duration: gap_duration,
                }
            } else {
                SegmentRenderJob::SharedCacheReference
            };
            jobs.push(SegmentJob {
                path: gap_path,
                timeline_duration: gap_duration,
                transition_out: None,
                render_job,
            });
            gap_segments += 1;
        }
        let pre_extension = clip_index
            .checked_sub(1)
            .and_then(|previous| clips[previous].transition_out.as_ref())
            .map(|transition| transition.incoming_handle())
            .unwrap_or(0.0);
        let post_extension = clip
            .transition_out
            .as_ref()
            .map(|transition| transition.outgoing_handle())
            .unwrap_or(0.0);
        let segment_path = clip_segment_cache_path(
            &cache_dir,
            project,
            clip,
            config,
            pre_extension,
            post_extension,
        );
        let render_job = if seen_cache_paths.insert(segment_path.clone()) {
            SegmentRenderJob::Clip {
                clip,
                pre_extension,
                post_extension,
            }
        } else {
            SegmentRenderJob::SharedCacheReference
        };
        jobs.push(SegmentJob {
            path: segment_path,
            timeline_duration: clip.duration,
            transition_out: clip.transition_out.clone(),
            render_job,
        });
        cursor = cursor.max(clip.end());
    }

    // count every enabled clip in the project, not just primary-video
    // segments — audio-only exports otherwise report "0 clips"
    let rendered_clips = project
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter())
        .filter(|clip| clip.enabled)
        .count();
    let next_job = AtomicUsize::new(0);
    let failure = Mutex::new(None);
    let worker_count = jobs.len().min(config.render_workers.clamp(1, 4));
    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            scope.spawn(|| {
                loop {
                    if export_cancelled(cancelled.as_ref())
                        || failure.lock().is_ok_and(|failure| failure.is_some())
                    {
                        break;
                    }
                    let job_index = next_job.fetch_add(1, Ordering::Relaxed);
                    let Some(job) = jobs.get(job_index) else {
                        break;
                    };
                    let result = match &job.render_job {
                        SegmentRenderJob::Gap { duration } => {
                            render_cached_segment(&job.path, |path| {
                                render_gap(project, *duration, path, config)
                            })
                        }
                        SegmentRenderJob::Clip {
                            clip,
                            pre_extension,
                            post_extension,
                        } => render_cached_segment(&job.path, |path| {
                            render_clip(
                                project,
                                clip,
                                path,
                                config,
                                *pre_extension,
                                *post_extension,
                            )
                        }),
                        SegmentRenderJob::SharedCacheReference => Ok(()),
                    };
                    if let Err(error) = result {
                        if let Ok(mut failure) = failure.lock()
                            && failure.is_none()
                        {
                            *failure = Some(error);
                        }
                        break;
                    }
                    if matches!(job.render_job, SegmentRenderJob::Clip { .. })
                        && let Some(progress) = &progress
                    {
                        progress.advance(format!(
                            "rendered clip {} of {}",
                            job_index + 1,
                            clips.len()
                        ));
                    }
                }
            });
        }
    });
    if export_cancelled(cancelled.as_ref()) {
        return Err(ExportError::Cancelled);
    }
    if let Ok(mut failure) = failure.lock()
        && let Some(error) = failure.take()
    {
        return Err(error);
    }
    let segments = jobs
        .into_iter()
        .map(|job| TimelineSegment {
            path: job.path,
            timeline_duration: job.timeline_duration,
            transition_out: job.transition_out,
        })
        .collect::<Vec<_>>();

    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    let visual_layers = collect_visual_layers(project);
    let audio_clips = collect_audio_clips(project);
    let needs_composite_pass = !visual_layers.is_empty() || !audio_clips.is_empty();
    let base_output = if needs_composite_pass {
        work.join("base-composite-input.mp4")
    } else {
        output.to_path_buf()
    };
    if let Some(progress) = &progress {
        progress.set_stage("joining primary timeline");
    }
    let intermediate_config;
    let primary_config = if needs_composite_pass {
        intermediate_config = ExportConfig {
            video_codec: "libx264".into(),
            preset: "veryfast".into(),
            crf: 12,
            audio_codec: "aac".into(),
            audio_bitrate: "192k".into(),
            pixel_format: "yuv420p".into(),
            color_space: "bt709".into(),
            export_start: None,
            export_end: None,
            preview_scale: 1.0,
            output_size: None,
            output_aspect: None,
            render_workers: 1,
            normalize_audio: false,
            tone_map_hdr: true,
            embed_subtitles: false,
            watermark_text: None,
            output_fps: None,
            stream_copy: false,
        };
        &intermediate_config
    } else {
        config
    };
    render_primary_timeline(
        &segments,
        work,
        &base_output,
        primary_config,
        project.frame_rate,
    )?;
    if needs_composite_pass {
        if let Some(progress) = &progress {
            progress.set_stage("compositing overlays and audio");
        }
        apply_composite_pass(
            project,
            &base_output,
            output,
            &visual_layers,
            &audio_clips,
            config,
            cancelled.clone(),
        )?;
    }

    let mut report_duration = effective_primary_duration(&segments);
    if let Some(range_duration) = export_range_duration(config, report_duration) {
        if let Some(progress) = &progress {
            progress.set_stage("trimming export range");
        }
        trim_export_range(output, work, config)?;
        report_duration = range_duration;
    }

    prune_render_cache(&cache_dir, 2 * 1024 * 1024 * 1024);

    if let Some(progress) = &progress {
        progress.advance("finished");
    }

    Ok(ExportReport {
        output: output.to_path_buf(),
        rendered_clips,
        gap_segments,
        stream_copied: false,
        duration_seconds: report_duration,
    })
}

/// LRU eviction for the segment cache by file mtime. The cache is the
/// reason iterating on one clip of a long timeline doesn't re-render the
/// world, so eviction stays generous — the bound exists for disk-space
/// politeness, not correctness.
fn prune_render_cache(cache_dir: &Path, maximum_bytes: u64) {
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return;
    };
    let mut files = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            metadata.is_file().then(|| {
                let modified = metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|duration| duration.as_secs())
                    .unwrap_or(0);
                (entry.path(), metadata.len(), modified)
            })
        })
        .collect::<Vec<_>>();
    let mut total = files.iter().map(|(_, size, _)| *size).sum::<u64>();
    if total <= maximum_bytes {
        return;
    }
    files.sort_by_key(|(_, _, modified)| *modified);
    for (path, size, _) in files {
        if total <= maximum_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

fn audio_output_codec_args(output: &Path, config: &ExportConfig) -> Vec<String> {
    if output
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("wav"))
    {
        vec!["-c:a".into(), "pcm_s16le".into()]
    } else {
        vec![
            "-c:a".into(),
            config.audio_codec.clone(),
            "-b:a".into(),
            config.audio_bitrate.clone(),
        ]
    }
}

fn apply_two_pass_loudness_export(output: &Path, config: &ExportConfig) -> Result<(), ExportError> {
    if !config.normalize_audio {
        return Ok(());
    }
    let probe_args = vec![
        "-hide_banner".into(),
        "-i".into(),
        output.to_string_lossy().into_owned(),
        "-af".into(),
        "loudnorm=I=-16:TP=-1.5:LRA=11:print_format=json".into(),
        "-f".into(),
        "null".into(),
        "-".into(),
    ];
    let probe = Command::new("ffmpeg")
        .args(&probe_args)
        .output()
        .map_err(ExportError::Spawn)?;
    let stderr = String::from_utf8_lossy(&probe.stderr);
    let Some(json_start) = stderr.rfind('{') else {
        return Err(ExportError::InvalidInput(
            "loudness measurement produced no JSON".into(),
        ));
    };
    let Some(json_end) = stderr.rfind('}') else {
        return Err(ExportError::InvalidInput(
            "loudness measurement JSON was incomplete".into(),
        ));
    };
    if json_end <= json_start {
        return Err(ExportError::InvalidInput(
            "loudness measurement JSON was malformed".into(),
        ));
    }
    let measurement: serde_json::Value = serde_json::from_str(&stderr[json_start..=json_end])
        .map_err(|error| {
            ExportError::InvalidInput(format!("loudness measurement JSON parse failed: {error}"))
        })?;
    let field = |name: &str| -> Result<String, ExportError> {
        measurement
            .get(name)
            .and_then(|value| value.as_str())
            .map(str::to_owned)
            .ok_or_else(|| {
                ExportError::InvalidInput(format!("loudness measurement missing {name}"))
            })
    };
    let filter = format!(
        "loudnorm=I=-16:TP=-1.5:LRA=11:measured_I={}:measured_TP={}:measured_LRA={}:measured_thresh={}:offset={}:linear=true,aresample=48000:ocl=stereo",
        field("input_i")?,
        field("input_tp")?,
        field("input_lra")?,
        field("input_thresh")?,
        field("target_offset")?
    );
    let extension = output
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("mp4");
    let mut temporary_name = output
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("export"))
        .to_os_string();
    temporary_name.push(format!(".loudnorm-{}.{}", std::process::id(), extension));
    let temporary = output.with_file_name(temporary_name);
    let video_probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_type",
            "-of",
            "csv=p=0",
            &output.to_string_lossy(),
        ])
        .output()
        .map_err(ExportError::Spawn)?;
    let has_video = !video_probe.stdout.is_empty();
    let mut args = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-i".into(),
        output.to_string_lossy().into_owned(),
    ];
    if has_video {
        args.extend([
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "0:a:0".into(),
            "-c:v".into(),
            "copy".into(),
        ]);
    } else {
        args.extend(["-map".into(), "0:a:0".into()]);
    }
    args.extend(["-af".into(), filter]);
    args.extend(audio_output_codec_args(output, config));
    args.extend(["-map_chapters".into(), "0".into()]);
    args.push(temporary.to_string_lossy().into_owned());
    let result = run_ffmpeg(&args, "two-pass loudness normalization");
    if result.is_ok() && temporary.exists() {
        fs::rename(&temporary, output)?;
    } else {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn apply_master_volume_export(
    project: &Project,
    output: &Path,
    config: &ExportConfig,
) -> Result<(), ExportError> {
    let Some(filter) = master_volume_filter(project) else {
        return Ok(());
    };
    let extension = output
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("mp4");
    let mut temporary_name = output
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("export"))
        .to_os_string();
    temporary_name.push(format!(".master-{}.{}", std::process::id(), extension));
    let temporary = output.with_file_name(temporary_name);
    let args = vec![
        "-hide_banner".into(),
        "-y".into(),
        "-i".into(),
        output.to_string_lossy().into_owned(),
        "-map".into(),
        "0".into(),
        "-c:v".into(),
        "copy".into(),
        "-af".into(),
        filter,
        "-c:a".into(),
        config.audio_codec.clone(),
        "-b:a".into(),
        config.audio_bitrate.clone(),
        "-map_chapters".into(),
        "0".into(),
        temporary.to_string_lossy().into_owned(),
    ];
    let result = run_ffmpeg(&args, "master volume automation");
    if result.is_ok() && temporary.exists() {
        fs::rename(&temporary, output)?;
    } else {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn embed_caption_subtitles(
    project: &Project,
    output: &Path,
    config: &ExportConfig,
) -> Result<(), ExportError> {
    if !config.embed_subtitles {
        return Ok(());
    }
    let extension = output
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let subtitle_codec = match extension.as_str() {
        "mp4" | "mov" | "m4v" => "mov_text",
        "mkv" => "subrip",
        _ => return Ok(()),
    };
    let export_start = config.export_start.unwrap_or(0.0).max(0.0);
    let export_end = config.export_end.unwrap_or(f64::INFINITY);
    let mut captions = Vec::new();
    for track in &project.tracks {
        if !track.name.to_ascii_lowercase().contains("caption") {
            continue;
        }
        for clip in &track.clips {
            let Some(text) = clip
                .text_content
                .as_ref()
                .filter(|text| !text.trim().is_empty())
            else {
                continue;
            };
            let start = clip.timeline_start.max(export_start);
            let end = clip.end().min(export_end);
            if end > start {
                captions.push(crate::captions::Caption {
                    start: start - export_start,
                    end: end - export_start,
                    text: text.clone(),
                });
            }
        }
    }
    if captions.is_empty() {
        return Ok(());
    }
    captions.sort_by(|left, right| left.start.total_cmp(&right.start));
    let subtitle_path = output.with_extension(format!("subtitles-{}.srt", std::process::id()));
    std::fs::write(&subtitle_path, crate::captions::write_srt(&captions))
        .map_err(ExportError::Io)?;
    let temporary = output.with_extension(format!("subtitled-{}.mp4", std::process::id()));
    let result = run_ffmpeg(
        &[
            "-hide_banner".into(),
            "-y".into(),
            "-i".into(),
            output.to_string_lossy().into_owned(),
            "-i".into(),
            subtitle_path.to_string_lossy().into_owned(),
            "-map".into(),
            "0".into(),
            "-map".into(),
            "1:0".into(),
            "-c".into(),
            "copy".into(),
            "-c:s".into(),
            subtitle_codec.into(),
            temporary.to_string_lossy().into_owned(),
        ],
        "embed captions",
    );
    let _ = std::fs::remove_file(&subtitle_path);
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    std::fs::rename(&temporary, output).map_err(ExportError::Io)
}

fn embed_marker_chapters(
    project: &Project,
    output: &Path,
    config: &ExportConfig,
) -> Result<(), ExportError> {
    if project.markers.is_empty() {
        return Ok(());
    }
    let supported = output
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "mp4" | "mov" | "m4v" | "mkv"
            )
        });
    if !supported {
        return Ok(());
    }
    let project_duration = project.duration();
    let range_start = config.export_start.unwrap_or(0.0).max(0.0);
    let range_end = config
        .export_end
        .unwrap_or(project_duration)
        .min(project_duration);
    let mut markers = project
        .markers
        .iter()
        .filter(|marker| marker.time >= range_start && marker.time < range_end)
        .cloned()
        .collect::<Vec<_>>();
    markers.sort_by(|left, right| left.time.total_cmp(&right.time));
    if markers.is_empty() {
        return Ok(());
    }
    let mut metadata = String::from(";FFMETADATA1\n");
    let export_duration = (range_end - range_start).max(0.001);
    // mp4 chapter starts derive cumulatively from zero — without a leading
    // chapter, everything before the first marker inherits its title
    let leading = markers.first().map_or(0.0, |m| m.time - range_start) > 0.05;
    if leading {
        let lead_end = (markers.first().map_or(0.0, |m| m.time - range_start) * 1000.0).round() as u64;
        metadata.push_str(&format!(
            "[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND={lead_end}\ntitle=start\n"
        ));
    }
    for (index, marker) in markers.iter().enumerate() {
        let start = ((marker.time - range_start).max(0.0) * 1000.0).round() as u64;
        let end_time = markers
            .get(index + 1)
            .map(|next| next.time - range_start)
            .unwrap_or(export_duration)
            .min(export_duration);
        let end = (end_time.max((start as f64 + 1.0) / 1000.0) * 1000.0).round() as u64;
        let title = marker
            .name
            .replace('\\', "\\\\")
            .replace(';', "\\;")
            .replace('#', "\\#")
            .replace('=', "\\=")
            .replace('\n', " ");
        metadata.push_str(&format!(
            "[CHAPTER]\nTIMEBASE=1/1000\nSTART={start}\nEND={end}\ntitle={title}\n"
        ));
    }
    let metadata_path = output.with_extension("chapters.ffmetadata");
    let extension = output
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("mp4");
    let stem = output
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("export");
    let chaptered_path = output.with_file_name(format!("{stem}.chaptered.{extension}"));
    fs::write(&metadata_path, metadata)?;
    let args = vec![
        "-hide_banner".into(),
        "-y".into(),
        "-i".into(),
        output.to_string_lossy().into_owned(),
        "-i".into(),
        metadata_path.to_string_lossy().into_owned(),
        "-map".into(),
        "0".into(),
        "-map_metadata".into(),
        "1".into(),
        "-map_chapters".into(),
        "1".into(),
        "-c".into(),
        "copy".into(),
        "-movflags".into(),
        "+faststart".into(),
        chaptered_path.to_string_lossy().into_owned(),
    ];
    let result = run_ffmpeg(&args, "chapter metadata embedding");
    let _ = fs::remove_file(&metadata_path);
    if result.is_ok() && chaptered_path.exists() {
        fs::rename(&chaptered_path, output)?;
    } else {
        let _ = fs::remove_file(&chaptered_path);
    }
    result
}

fn export_range_duration(config: &ExportConfig, duration: f64) -> Option<f64> {
    let start = config.export_start.unwrap_or(0.0).max(0.0);
    let end = config.export_end.unwrap_or(duration).min(duration);
    (end > start && (start > 0.000_001 || end < duration - 0.000_001)).then_some(end - start)
}

fn color_metadata_args(config: &ExportConfig) -> Vec<String> {
    match config.color_space.as_str() {
        "bt2020pq" => vec![
            "-color_primaries".into(),
            "bt2020".into(),
            "-color_trc".into(),
            "smpte2084".into(),
            "-colorspace".into(),
            "bt2020nc".into(),
        ],
        "bt2020hlg" => vec![
            "-color_primaries".into(),
            "bt2020".into(),
            "-color_trc".into(),
            "arib-std-b67".into(),
            "-colorspace".into(),
            "bt2020nc".into(),
        ],
        _ => vec![
            "-color_primaries".into(),
            "bt709".into(),
            "-color_trc".into(),
            "bt709".into(),
            "-colorspace".into(),
            "bt709".into(),
        ],
    }
}

fn video_quality_args(config: &ExportConfig) -> Vec<String> {
    let codec = config.video_codec.as_str();
    if codec.contains("nvenc") {
        vec![
            "-preset".into(),
            config.preset.clone(),
            "-cq".into(),
            config.crf.to_string(),
        ]
    } else if codec.contains("prores") {
        let profile = if config.pixel_format.contains("444") {
            "4"
        } else {
            "3"
        };
        vec!["-profile:v".into(), profile.into()]
    } else if codec.contains("av1") {
        vec![
            "-cpu-used".into(),
            match config.preset.as_str() {
                "slow" => "4",
                "medium" => "6",
                _ => "8",
            }
            .into(),
            "-crf".into(),
            config.crf.to_string(),
            "-b:v".into(),
            "0".into(),
        ]
    } else if codec.contains("vpx") {
        vec![
            "-deadline".into(),
            "good".into(),
            "-cpu-used".into(),
            "4".into(),
            "-crf".into(),
            config.crf.to_string(),
            "-b:v".into(),
            "0".into(),
        ]
    } else {
        vec![
            "-preset".into(),
            config.preset.clone(),
            "-crf".into(),
            config.crf.to_string(),
        ]
    }
}

fn push_color_metadata(args: &mut Vec<String>, config: &ExportConfig) {
    args.extend(color_metadata_args(config));
}

fn trim_export_range(output: &Path, work: &Path, config: &ExportConfig) -> Result<(), ExportError> {
    let untrimmed = work.join("untrimmed-export.mp4");
    if untrimmed.exists() {
        fs::remove_file(&untrimmed)?;
    }
    fs::rename(output, &untrimmed)?;
    let start = config.export_start.unwrap_or(0.0).max(0.0);
    let mut args = vec![
        "-hide_banner".into(),
        "-y".into(),
        "-ss".into(),
        format_number(start),
        "-i".into(),
        untrimmed.to_string_lossy().into_owned(),
    ];
    if let Some(end) = config.export_end {
        let duration = (end - start).max(0.0);
        args.extend(["-t".into(), format_number(duration)]);
    }
    args.extend([
        "-map".into(),
        "0".into(),
        "-c:v".into(),
        config.video_codec.clone(),
        "-pix_fmt".into(),
        config.pixel_format.clone(),
        "-c:a".into(),
        config.audio_codec.clone(),
        "-b:a".into(),
        config.audio_bitrate.clone(),
    ]);
    args.extend(["-movflags".into(), "+faststart".into()]);
    args.extend(video_quality_args(config));
    push_color_metadata(&mut args, config);
    args.push(output.to_string_lossy().into_owned());
    run_ffmpeg(&args, "export range trim")
}

/// Flattens compound clips (nested timelines) into renderable media by
/// pre-rendering each unique compound to a cached intermediate once.
/// Recursion depth is bounded — a compound may contain compounds, but
/// cycles are rejected at validation before this ever runs.
fn prepare_compound_clips(
    project: &mut Project,
    work: &Path,
    config: &ExportConfig,
    depth: usize,
    cancelled: Option<Arc<AtomicBool>>,
) -> Result<(), ExportError> {
    if depth >= 6 {
        return Err(ExportError::InvalidInput(
            "compound clip nesting exceeds six levels".into(),
        ));
    }
    for track_index in 0..project.tracks.len() {
        for clip_index in 0..project.tracks[track_index].clips.len() {
            // lottie clips rasterize+transcode into qtrle movs first, then
            // ride the exact same rewrite compound clips get — the graph
            // downstream only ever sees ordinary video
            let lottie_rewrite = {
                let clip = &project.tracks[track_index].clips[clip_index];
                clip.asset.media_type == crate::model::AssetType::Lottie
            };
            if lottie_rewrite {
                let clip = &mut project.tracks[track_index].clips[clip_index];
                let cache = work.join("lottie-cache");
                match crate::lottie::transcode_to_video(
                    std::path::Path::new(&clip.asset.path),
                    &cache,
                ) {
                    Ok(mov) => {
                        clip.asset.path = mov.to_string_lossy().into_owned();
                        clip.asset.media_type = crate::model::AssetType::Video;
                    }
                    Err(error) => {
                        return Err(ExportError::InvalidInput(format!(
                            "lottie transcode failed: {error}"
                        )));
                    }
                }
                continue;
            }
            let (compound_path, clip_id) = {
                let clip = &project.tracks[track_index].clips[clip_index];
                if clip.asset.media_type != crate::model::AssetType::Compound {
                    continue;
                }
                (clip.asset.path.clone(), clip.id.clone())
            };
            let nested = Project::load_json(&compound_path).map_err(|error| {
                ExportError::InvalidInput(format!(
                    "compound clip {clip_id} project load failed: {error}"
                ))
            })?;
            let safe_id = clip_id
                .chars()
                .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
                .collect::<String>();
            let nested_output =
                work.join(format!("compound-{safe_id}-{track_index}-{clip_index}.mp4"));
            export_project_with_depth(
                &nested,
                &nested_output,
                config,
                depth + 1,
                cancelled.clone(),
                None,
            )?;
            let clip = &mut project.tracks[track_index].clips[clip_index];
            clip.asset.path = nested_output.to_string_lossy().into_owned();
            clip.asset.media_type = crate::model::AssetType::Video;
        }
    }
    Ok(())
}

fn effective_primary_duration(segments: &[TimelineSegment]) -> f64 {
    segments
        .iter()
        .map(|segment| segment.timeline_duration)
        .sum()
}

fn render_primary_timeline(
    segments: &[TimelineSegment],
    work: &Path,
    output: &Path,
    config: &ExportConfig,
    frame_rate: f64,
) -> Result<(), ExportError> {
    let has_transitions = segments
        .iter()
        .any(|segment| segment.transition_out.is_some());
    if !has_transitions {
        return render_primary_concat(segments, work, output, config);
    }
    render_primary_filter(segments, output, config, frame_rate)
}

fn render_primary_concat(
    segments: &[TimelineSegment],
    work: &Path,
    output: &Path,
    config: &ExportConfig,
) -> Result<(), ExportError> {
    let concat_path = work.join("concat.txt");
    let concat = segments
        .iter()
        .map(|segment| format!("file '{}'", escape_concat_path(&segment.path)))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&concat_path, concat)?;
    let mut args = vec![
        "-hide_banner".into(),
        "-y".into(),
        "-f".into(),
        "concat".into(),
        "-safe".into(),
        "0".into(),
        "-i".into(),
        concat_path.to_string_lossy().into_owned(),
        "-c:v".into(),
        config.video_codec.clone(),
        "-vf".into(),
        final_video_filter(config),
        "-pix_fmt".into(),
        config.pixel_format.clone(),
        "-c:a".into(),
        config.audio_codec.clone(),
        "-b:a".into(),
        config.audio_bitrate.clone(),
    ];
    args.extend(["-movflags".into(), "+faststart".into()]);
    args.extend(video_quality_args(config));
    push_color_metadata(&mut args, config);
    args.push(output.to_string_lossy().into_owned());
    run_ffmpeg(&args, "primary timeline concatenation")
}

/// Builds the concatenated primary-track video chain as one filter
/// program: per-clip temporal prefix (trim/speed/reverse), xfade
/// transitions with handle-aware overlap timing, and per-clip effect
/// chains. The output label `[pbase]` is what every overlay, text and
/// adjustment stage composites onto — the primary track is always the
/// base layer, matching how NLEs treat V1.
fn render_primary_filter(
    segments: &[TimelineSegment],
    output: &Path,
    config: &ExportConfig,
    frame_rate: f64,
) -> Result<(), ExportError> {
    // ffmpeg 4.4 xfade corrupts its transition timing when acrossfade shares
    // the filtergraph: the audio branch scheduling makes xfade flush the
    // transition at the first input's EOF boundary instead of completing the
    // mix (verified against standalone xfade reproductions). Audio is
    // therefore composed in a separate pass and muxed into the video pass.
    let has_any_transition = segments.iter().any(|segment| segment.transition_out.is_some());
    let audio_mix = if has_any_transition && segments.len() > 1 {
        let mix_path = output.with_extension("transitionmix.wav");
        let mut audio_args = vec!["-hide_banner".into(), "-y".into()];
        for segment in segments {
            audio_args.extend(["-i".into(), segment.path.to_string_lossy().into_owned()]);
        }
        let mut filters = Vec::new();
        for index in 0..segments.len() {
            filters.push(format!("[{index}:a]asetpts=PTS-STARTPTS[sa{index}]"));
        }
        let mut audio_label = "sa0".to_string();
        let mut accumulated = segments
            .first()
            .map(|segment| segment.timeline_duration)
            .unwrap_or(0.0);
        for index in 1..segments.len() {
            let output_audio = format!("xa{index}");
            if let Some(transition) = segments[index - 1].transition_out.as_ref() {
                let duration = quantize_frames(
                    transition.duration.min(accumulated).max(0.01),
                    frame_rate,
                );
                filters.push(format!(
                    "[{audio_label}][sa{index}]acrossfade=d={}:c1=tri:c2=tri[{output_audio}]",
                    format_number(duration),
                ));
            } else {
                filters.push(format!(
                    "[{audio_label}][sa{index}]concat=n=2:v=0:a=1[{output_audio}]",
                ));
            }
            accumulated += segments[index].timeline_duration;
            audio_label = output_audio;
        }
        filters.push(format!(
            "[{audio_label}]aformat=sample_rates=48000:channel_layouts=stereo[afinal]"
        ));
        audio_args.extend([
            "-filter_complex".into(),
            filters.join(";"),
            "-map".into(),
            "[afinal]".into(),
            "-c:a".into(),
            "pcm_s16le".into(),
            mix_path.to_string_lossy().into_owned(),
        ]);
        run_ffmpeg(&audio_args, "primary timeline transition audio composition")?;
        Some(mix_path)
    } else {
        None
    };

    let mut args = vec!["-hide_banner".into(), "-y".into()];
    for segment in segments {
        args.extend(["-i".into(), segment.path.to_string_lossy().into_owned()]);
    }
    let audio_input_index = if let Some(mix) = &audio_mix {
        args.extend(["-i".into(), mix.to_string_lossy().into_owned()]);
        Some(segments.len())
    } else {
        None
    };

    let mut filters = Vec::new();
    for index in 0..segments.len() {
        filters.push(format!(
            "[{index}:v]settb=1/1000000,setpts=PTS-STARTPTS[sv{index}]"
        ));
        if audio_input_index.is_none() {
            filters.push(format!("[{index}:a]asetpts=PTS-STARTPTS[sa{index}]"));
        }
    }
    let mut video_label = "sv0".to_string();
    let mut audio_label = "sa0".to_string();
    let mut current_timeline_duration = segments
        .first()
        .map(|segment| segment.timeline_duration)
        .unwrap_or(0.0);
    for index in 1..segments.len() {
        let output_video = format!("xv{index}");
        let output_audio = format!("xa{index}");
        if let Some(transition) = segments[index - 1].transition_out.as_ref() {
            let duration = quantize_frames(
                transition.duration.min(current_timeline_duration).max(0.01),
                frame_rate,
            );
            let offset = quantize_frames(
                transition.offset_within_outgoing(current_timeline_duration),
                frame_rate,
            );
            filters.push(format!(
                "[{video_label}][sv{index}]xfade=transition={}:duration={}:offset={}[{output_video}]",
                xfade_transition_name(transition),
                format_number(duration),
                format_number(offset),
            ));
            if audio_input_index.is_none() {
                filters.push(format!(
                    "[{audio_label}][sa{index}]acrossfade=d={}:c1=tri:c2=tri[{output_audio}]",
                    format_number(duration),
                ));
                audio_label = output_audio;
            }
            // Transition overlap consumes media handles outside the nominal clip range,
            // so the timeline position of the next cut does not move.
            current_timeline_duration += segments[index].timeline_duration;
        } else {
            if audio_input_index.is_none() {
                filters.push(format!(
                    "[{video_label}][{audio_label}][sv{index}][sa{index}]concat=n=2:v=1:a=1[{output_video}][{output_audio}]",
                ));
                audio_label = output_audio;
            } else {
                filters.push(format!(
                    "[{video_label}][sv{index}]concat=n=2:v=1:a=0[{output_video}]",
                ));
            }
            current_timeline_duration += segments[index].timeline_duration;
        }
        video_label = output_video;
    }
    filters.push(format!(
        "[{}]{}[vfinal]",
        video_label,
        final_video_filter(config)
    ));
    args.extend(["-filter_complex".into(), filters.join(";")]);
    args.extend(["-map".into(), "[vfinal]".into()]);
    if let Some(audio_index) = audio_input_index {
        args.extend(["-map".into(), format!("{audio_index}:a")]);
    } else {
        let final_audio_chain = "aformat=sample_rates=48000:channel_layouts=stereo";
        // Audio branches were already part of the filtergraph above.
        args.extend(["-map".into(), "[afinal]".into()]);
        // Append the final audio chain into the graph.
        if let Some(pos) = args.iter().position(|arg| arg == "-filter_complex") {
            let mut graph = args[pos + 1].clone();
            graph.push_str(&format!(";[{audio_label}]{final_audio_chain}[afinal]"));
            args[pos + 1] = graph;
        }
    }
    args.extend([
        "-c:v".into(),
        config.video_codec.clone(),
        "-c:a".into(),
        config.audio_codec.clone(),
        "-b:a".into(),
        config.audio_bitrate.clone(),
        "-movflags".into(),
        "+faststart".into(),
    ]);
    args.extend(video_quality_args(config));
    push_color_metadata(&mut args, config);
    // xfade output length derives from stream timestamps and overshoots the
    // exact timeline by up to one frame when a transition ends exactly on a
    // media boundary, so clamp the composition to the exact timeline length.
    args.extend(["-t".into(), format_time(current_timeline_duration)]);
    args.push(output.to_string_lossy().into_owned());
    let result = run_ffmpeg(&args, "primary timeline transition composition");
    if let Some(mix) = &audio_mix {
        let _ = std::fs::remove_file(mix);
    }
    result
}

struct ClipHandleTiming {
    actual_source_start: f64,
    source_duration: f64,
    missing_pre_seconds: f64,
    missing_post_seconds: f64,
}

fn clip_handle_timing(clip: &Clip, pre_extension: f64, post_extension: f64) -> ClipHandleTiming {
    let desired_source_start = clip.source_in - pre_extension * clip.speed;
    let desired_source_end = clip.source_out() + post_extension * clip.speed;
    let media_duration = crate::media::probe_media(&clip.asset.path)
        .ok()
        .map(|info| info.duration);
    let actual_source_start = desired_source_start.max(0.0);
    let actual_source_end = if clip.loop_source {
        desired_source_end
    } else {
        media_duration
            .map(|duration| desired_source_end.min(duration))
            .unwrap_or(desired_source_end)
    };
    let source_duration = (actual_source_end - actual_source_start).max(0.001);
    let missing_pre_seconds = ((actual_source_start - desired_source_start) / clip.speed).max(0.0);
    let missing_post_seconds = ((desired_source_end - actual_source_end) / clip.speed).max(0.0);
    ClipHandleTiming {
        actual_source_start,
        source_duration,
        missing_pre_seconds,
        missing_post_seconds,
    }
}

fn preview_input_path(clip: &Clip) -> String {
    clip.asset
        .proxy_path
        .as_deref()
        .filter(|path| Path::new(path).exists())
        .unwrap_or(&clip.asset.path)
        .to_owned()
}

// compound clips are nested project files ffmpeg cannot decode; preview
// renders the nested project once into the shared cache and then treats the
// render as the clip's media. Keyed by path + mtime so edits inside the
// nested project invalidate like proxy caches do.
pub fn compound_cache_render(
    compound_path: &str,
    width: u32,
    height: u32,
    frame_rate: f64,
) -> Option<String> {
    let clip_path = compound_path;
    let source = Path::new(clip_path);
    let meta = std::fs::metadata(source).ok()?;
    let stamp = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut key = format!("{}-{stamp}-{}", clip_path, meta.len());
    key = key
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    let dir = std::env::temp_dir().join(".rustcut-render-cache");
    std::fs::create_dir_all(&dir).ok();
    let cached = dir.join(format!("compound-preview-{key}.mp4"));
    if cached.exists() {
        return Some(cached.to_string_lossy().into_owned());
    }
    let nested = crate::model::Project::load_json(source).ok()?;
    let mut config = ExportConfig::default();
    config.output_size = Some((width, height));
    config.output_fps = Some(frame_rate);
    if export_project_with_config(&nested, &cached, &config).is_ok() && cached.exists() {
        Some(cached.to_string_lossy().into_owned())
    } else {
        None
    }
}

fn preview_lottie_source(clip: &Clip) -> Option<String> {
    if clip.asset.media_type != crate::model::AssetType::Lottie {
        return None;
    }
    let cache = std::env::temp_dir().join(".rustcut-render-cache");
    crate::lottie::transcode_to_video(std::path::Path::new(&clip.asset.path), &cache)
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
}

fn preview_compound_source(clip: &Clip, project: &Project) -> Option<String> {
    if clip.asset.media_type == crate::model::AssetType::Lottie {
        return preview_lottie_source(clip);
    }
    if clip.asset.media_type != crate::model::AssetType::Compound {
        return None;
    }
    compound_cache_render(
        &clip.asset.path,
        project.canvas.width,
        project.canvas.height,
        project.frame_rate,
    )
}

/// Per-input temporal normalization: seeks, trims and rate-maps each
/// source segment before any compositing touches it. Speed ramps are
/// integrated piecewise here (constant-rate slices from `editing.rs`),
/// because PTS arithmetic downstream assumes uniform frame cadence.
fn temporal_video_prefix(
    project: &Project,
    clip: &Clip,
    missing_pre_seconds: f64,
    missing_post_seconds: f64,
) -> String {
    let mut prefix = if clip.reverse {
        "reverse,".to_string()
    } else {
        String::new()
    };
    // Padding frames are inserted before the fps-conversion in the filter
    // chain, so they are counted in source frames: a 10fps input padded with
    // project-rate frame counts would freeze three times too long.
    let source_fps = crate::media::probe_media(&clip.asset.path)
        .ok()
        .and_then(|info| info.frame_rate)
        .filter(|fps| fps.is_finite() && *fps > 0.0)
        .unwrap_or(project.frame_rate);
    let pre_frames = (missing_pre_seconds * clip.speed * source_fps).round() as u32;
    let post_frames = (missing_post_seconds * clip.speed * source_fps).round() as u32;
    if pre_frames > 0 || post_frames > 0 {
        prefix.push_str(&format!(
            "tpad=start={}:start_mode=clone:stop={}:stop_mode=clone,",
            pre_frames, post_frames
        ));
    }
    prefix
}

/// Pads a clip's video to the segment window the transition math expects:
/// transition handles consume frames beyond the cut point, sourced either
/// from the media's own outtakes or by cloning edge frames when the media
/// runs out — CapCut's freeze-the-edge behavior, which avoids inventing
/// motion the source never had.
fn padded_video_filter(
    project: &Project,
    clip: &Clip,
    config: &ExportConfig,
    missing_pre_seconds: f64,
    missing_post_seconds: f64,
    pre_extension: f64,
    post_extension: f64,
) -> String {
    format!(
        "{}{}",
        temporal_video_prefix(project, clip, missing_pre_seconds, missing_post_seconds),
        video_filter_chain(project, clip, config, pre_extension, post_extension)
    )
}

fn blur_fill_video_graph(
    project: &Project,
    clip: &Clip,
    config: &ExportConfig,
    missing_pre_seconds: f64,
    missing_post_seconds: f64,
    pre_extension: f64,
    post_extension: f64,
) -> String {
    let temporal = temporal_video_prefix(project, clip, missing_pre_seconds, missing_post_seconds);
    let mut foreground_pre = Vec::new();
    if let Some(crop) = animated_crop_filter(clip, project.frame_rate) {
        foreground_pre.push(crop);
    }
    if let Some(mask) = mask_filter(clip, true, 0.0) {
        foreground_pre.push(mask);
    }
    let foreground_pre = if foreground_pre.is_empty() {
        String::new()
    } else {
        format!("{},", foreground_pre.join(","))
    };
    let regular = video_filter_chain(project, clip, config, pre_extension, post_extension);
    let fit_start = match clip.fit_mode {
        crate::model::FitMode::BlurFill => {
            let fit_prefix = format!(
                "scale={}x{}:force_original_aspect_ratio=decrease,pad={}:{}:(ow-iw)/2:(oh-ih)/2:color={}",
                project.canvas.width,
                project.canvas.height,
                project.canvas.width,
                project.canvas.height,
                project.canvas.background
            );
            regular.find(&fit_prefix).unwrap_or(0)
        }
        _ => 0,
    };
    let post_fit = regular.get(fit_start..).unwrap_or_default();
    // Remove the normal fit scale/pad prefix from the post-fit chain. Foreground
    // scaling happens in the dedicated foreground branch below.
    let fit_prefix = format!(
        "scale={}x{}:force_original_aspect_ratio=decrease,pad={}:{}:(ow-iw)/2:(oh-ih)/2:color={},",
        project.canvas.width,
        project.canvas.height,
        project.canvas.width,
        project.canvas.height,
        project.canvas.background
    );
    let post_fit = post_fit.strip_prefix(&fit_prefix).unwrap_or(post_fit);
    format!(
        "[0:v]{temporal}split=2[blurbg][blurfg];[blurbg]scale={w}x{h}:force_original_aspect_ratio=increase,crop={w}:{h},gblur=sigma=28[blurbackground];[blurfg]{foreground_pre}scale={w}x{h}:force_original_aspect_ratio=decrease[blurforeground];[blurbackground][blurforeground]overlay=(W-w)/2:(H-h)/2[blurfitted];[blurfitted]{post_fit}[blurout]",
        w = project.canvas.width,
        h = project.canvas.height,
    )
}

/// Primary clips deserve the same transform animation as overlays: scale,
/// rotation and position keyframes recompose the rendered frame over the
/// canvas background inside the segment render itself.
fn primary_transform_animation_needed(clip: &Clip) -> bool {
    let nondefault = clip.transform.x.abs() > 0.000_001
        || clip.transform.y.abs() > 0.000_001
        || (clip.transform.scale_x - 1.0).abs() > 0.000_001
        || (clip.transform.scale_y - 1.0).abs() > 0.000_001
        || clip.transform.rotation_degrees.abs() > 0.000_001
        || clip.transform.flip_horizontal
        || clip.transform.flip_vertical;
    let animated = clip.keyframes.iter().any(|track| {
        matches!(
            track.property.as_str(),
            "transform.x"
                | "transform.y"
                | "transform.scale_x"
                | "transform.scale_y"
                | "transform.scale"
                | "transform.rotation"
                | "transform.rotation_degrees"
                | "opacity"
        ) && track.points.len() > 1
    });
    nondefault || animated || (clip.opacity - 1.0).abs() > 0.000_001
}

fn primary_transform_graph(
    project: &Project,
    clip: &Clip,
    input_label: &str,
    output_label: &str,
    pre_extension: f64,
) -> String {
    let time_origin = pre_extension;
    let scale_x = keyframed_time_expression(
        clip,
        "transform.scale_x",
        clip.transform.scale_x,
        time_origin,
    );
    let scale_y = keyframed_time_expression(
        clip,
        "transform.scale_y",
        clip.transform.scale_y,
        time_origin,
    );
    let rotation = keyframed_time_expression(
        clip,
        "transform.rotation_degrees",
        clip.transform.rotation_degrees,
        time_origin,
    );
    let x_expression = format!(
        "{}+(0.5-{})*w",
        keyframed_time_expression(clip, "transform.x", clip.transform.x, time_origin),
        format_number(clip.transform.anchor_x)
    );
    let y_expression = format!(
        "{}+(0.5-{})*h",
        keyframed_time_expression(clip, "transform.y", clip.transform.y, time_origin),
        format_number(clip.transform.anchor_y)
    );
    let opacity_expression = format!(
        "min(max({},0),1)",
        keyframed_time_expression_with_var(clip, "opacity", clip.opacity, time_origin, "T")
    );
    // no flip handling here on purpose: the input segment already went
    // through video_filter_chain_impl, which applies hflip/vflip exactly
    // once — flipping here again cancelled the transform out entirely
    // (measured: flipped export pixel-identical to unflipped)
    let exact_duration = ((clip.duration + pre_extension) * project.frame_rate).round().max(1.0)
        / project.frame_rate;
    format!(
        // Order matters: rotate and geq run on the constant-size input
        // before the animated scale. ffmpeg freezes per-frame scale
        // re-evaluation when rotate sits downstream of changing frame
        // sizes, and geq outright segfaults there.
        "[{input}]format=rgba,rotate='{rot}*PI/180':c=none,geq=r='r(X,Y)':a='alpha(X,Y)*({opa})',scale=w='max(2,trunc(iw*({sx})/2)*2)':h='max(2,trunc(ih*({sy})/2)*2)':eval=frame[ptfg];color=c={bg}:size={w}x{h}:rate={fps},format=rgba,trim=end={dur},setpts=PTS-STARTPTS[ptbg];[ptbg][ptfg]overlay=x='(W-w)/2+({xexpr})':y='(H-h)/2+({yexpr})'[{output}]",
        input = input_label,
        sx = scale_x,
        sy = scale_y,
        rot = rotation,
        bg = sanitize_color(&project.canvas.background, "black"),
        w = project.canvas.width,
        h = project.canvas.height,
        fps = format_number(project.frame_rate),
        dur = format_time(exact_duration),
        opa = opacity_expression,
        xexpr = x_expression,
        yexpr = y_expression,
        output = output_label,
    )
}

/// Procedurally generated .cube LUTs for the built-in filter looks. CapCut
/// filters are LUT-driven; these cover the canonical set. Generated once per
/// export cache and reused across clips.
/// Materializes an embedded LUT preset as a .cube file because ffmpeg's
/// lut3d filter only reads files, not memory. Regenerated per export —
/// the file is small and this avoids any staleness question.
fn write_builtin_lut(dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    const SIZE: usize = 17;
    let transform: fn(f64, f64, f64) -> (f64, f64, f64) = match name {
        "cinematic" => |r, g, b| {
            // teal shadows, warm highlights: lift blue in shadows, push red in highlights
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            (
                (r + 0.06 * luma).min(1.0),
                (g + 0.02 * luma).min(1.0),
                (b + 0.08 * (1.0 - luma) - 0.04 * luma).clamp(0.0, 1.0),
            )
        },
        "vintage" => |r, g, b| {
            // faded blacks, warm cast, reduced contrast
            let fade = |v: f64| 0.08 + v * 0.82;
            (
                (fade(r) * 1.05).min(1.0),
                fade(g) * 0.98,
                (fade(b) * 0.88).min(1.0),
            )
        },
        "noir" => |r, g, b| {
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let contrast = (luma - 0.5) * 1.35 + 0.5;
            let v = contrast.clamp(0.0, 1.0);
            (v, v, v)
        },
        "vivid" => |r, g, b| {
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let boost = |v: f64| (luma + (v - luma) * 1.5).clamp(0.0, 1.0);
            ((boost(r) - 0.5) * 1.1 + 0.5, (boost(g) - 0.5) * 1.1 + 0.5, (boost(b) - 0.5) * 1.1 + 0.5)
        },
        "warm" => |r, g, b| ((r * 1.08).min(1.0), g * 1.0, (b * 0.9).max(0.0)),
        "cool" => |r, g, b| ((r * 0.92).max(0.0), g * 1.0, (b * 1.08).min(1.0)),
        _ => return None,
    };
    let mut contents = format!("TITLE \"rustcut {name}\"\nLUT_3D_SIZE {SIZE}\n");
    for b in 0..SIZE {
        for g in 0..SIZE {
            for r in 0..SIZE {
                let rf = r as f64 / (SIZE - 1) as f64;
                let gf = g as f64 / (SIZE - 1) as f64;
                let bf = b as f64 / (SIZE - 1) as f64;
                let (ro, go, bo) = transform(rf, gf, bf);
                contents.push_str(&format!(
                    "{} {} {}\n",
                    format_number(ro.clamp(0.0, 1.0)),
                    format_number(go.clamp(0.0, 1.0)),
                    format_number(bo.clamp(0.0, 1.0))
                ));
            }
        }
    }
    let path = dir.join(format!("lut-{name}.cube"));
    std::fs::write(&path, contents).ok()?;
    Some(path)
}

fn final_video_filter(config: &ExportConfig) -> String {
    let fps_filter = config
        .output_fps
        .filter(|fps| fps.is_finite() && *fps > 0.0)
        .map(|fps| format!("fps={},", format_number(fps)))
        .unwrap_or_default();
    let aspect_filter = config
        .output_aspect
        .filter(|(width, height)| *width > 0 && *height > 0)
        .map(|(width, height)| {
            let aspect = width as f64 / height as f64;
            format!(
                "crop=w='trunc(if(gt(iw/ih,{aspect}),ih*{aspect},iw)/2)*2':h='trunc(if(gt(iw/ih,{aspect}),ih,iw/{aspect})/2)*2':x='(iw-ow)/2':y='(ih-oh)/2',",
                aspect = format_number(aspect)
            )
        })
        .unwrap_or_default();
    let scale_filter = if let Some((width, height)) = config.output_size {
        let width = width.clamp(2, 7680);
        let height = height.clamp(2, 4320);
        format!("scale={width}:{height},")
    } else if (config.preview_scale - 1.0).abs() > 0.000_001 {
        let scale = config.preview_scale.clamp(0.1, 4.0);
        format!(
            "scale='max(2,trunc(iw*{})/2*2)':'max(2,trunc(ih*{})/2*2)',",
            format_number(scale),
            format_number(scale)
        )
    } else {
        String::new()
    };
    let watermark_filter = config
        .watermark_text
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| {
            format!(
                "drawtext=text='{}':x=w-tw-24:y=h-th-24:fontsize='max(16,h/24)':fontcolor=white@0.55:borderw=2:bordercolor=black@0.4,",
                escape_drawtext(text)
            )
        })
        .unwrap_or_default();
    {
        let hdr_conversion = match config.color_space.as_str() {
            "bt2020pq" => {
                "zscale=matrixin=bt709:primariesin=bt709:transferin=bt709:matrix=bt2020nc:primaries=bt2020:transfer=smpte2084:rangein=limited:range=limited,"
            }
            "bt2020hlg" => {
                "zscale=matrixin=bt709:primariesin=bt709:transferin=bt709:matrix=bt2020nc:primaries=bt2020:transfer=arib-std-b67:rangein=limited:range=limited,"
            }
            _ => "",
        };
        format!(
            "{fps_filter}{aspect_filter}{scale_filter}{watermark_filter}{hdr_conversion}format={}",
            config.pixel_format
        )
    }
}

pub struct PreviewStream {
    receiver: mpsc::Receiver<(u64, Vec<u8>)>,
    child: Arc<Mutex<Child>>,
    pub width: u32,
    pub height: u32,
    pub frame_rate: f64,
    pub start_time: f64,
}

impl PreviewStream {
    pub fn try_recv(&self) -> Result<(u64, Vec<u8>), mpsc::TryRecvError> {
        self.receiver.try_recv()
    }

    /// Freeze the decoder in place. Buffered frames stay valid — stream
    /// positions are deterministic — so a later resume picks up exactly
    /// where playback paused with zero process/graph startup cost.
    pub fn suspend(&self) {
        if let Ok(child) = self.child.lock() {
            unsafe {
                libc::kill(child.id() as i32, libc::SIGSTOP);
            }
        }
    }

    pub fn resume(&self) {
        if let Ok(child) = self.child.lock() {
            unsafe {
                libc::kill(child.id() as i32, libc::SIGCONT);
            }
        }
    }

    pub fn frame_time(&self, frame_index: u64) -> f64 {
        self.start_time + frame_index as f64 / self.frame_rate
    }
}

impl Drop for PreviewStream {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            // reap the child — kill alone leaves a defunct zombie until the
            // host process exits
            let _ = child.wait();
        }
    }
}

/// Starts a persistent FFmpeg decoder streaming the full composition as
/// rawvideo — transitions, overlays, text and all, through the same filter
/// graph the export uses, so realtime playback cannot drift from export
/// output. One long-lived process replaces per-frame process spawns: the
/// studio reads frames in presentation order for forward playback and
/// falls back to per-frame rendering for scrubbing, reverse shuttle,
/// accelerated rates and compare view, where ordered streaming cannot
/// serve random access.
///
/// Positioning is input-side and honest about what ffmpeg can express:
/// rawvideo's muxer fills pts gaps by cloning the first frame (a frozen
/// head-of-stream was the bug that forced the `setpts=PTS-STARTPTS`
/// discipline throughout this pipeline), and mid-timeline starts in
/// projects with transitions stream from zero — content stays exact,
/// startup just costs catch-up time.
pub fn start_primary_preview_stream(
    project: &Project,
    time: f64,
    config: &ExportConfig,
) -> Result<Option<PreviewStream>, ExportError> {
    let Some(track) = project.primary_video_track() else {
        return Ok(None);
    };
    let clips = track.ordered_clips();
    if clips.is_empty()
        || time < 0.0
        || time >= track.clips.iter().map(Clip::end).fold(0.0, f64::max)
    {
        return Ok(None);
    }

    let mut args = vec!["-hide_banner".into(), "-loglevel".into(), "error".into()];
    enum Segment<'a> {
        Clip {
            clip: &'a Clip,
            pre_extension: f64,
            post_extension: f64,
        },
        Gap(f64),
    }
    let mut segments = Vec::new();
    let mut cursor = 0.0;
    for (clip_index, clip) in clips.iter().enumerate() {
        let clip = *clip;
        if clip.timeline_start > cursor + 0.000_001 {
            segments.push(Segment::Gap(clip.timeline_start - cursor));
        }
        let pre_extension = clip_index
            .checked_sub(1)
            .and_then(|previous| clips[previous].transition_out.as_ref())
            .map(|transition| transition.incoming_handle())
            .unwrap_or(0.0);
        let post_extension = clip
            .transition_out
            .as_ref()
            .map(|transition| transition.outgoing_handle())
            .unwrap_or(0.0);
        segments.push(Segment::Clip {
            clip,
            pre_extension,
            post_extension,
        });
        cursor = cursor.max(clip.end());
    }

    // Skip segments that end before the playback start time: without this,
    // starting playback deep into a project makes the stream decode the
    // entire pre-roll first — startup cost proportional to playhead
    // position. Positioning is frame-index based (select='gte(n,N)'), never
    // pts-based: concat/xfade output timestamps are not edit-aligned, but
    // frame ordering is linear at the project rate (verified against the
    // per-frame renderer through transitions). Input-side skipping
    // undershoots by a fixed margin and the frame-select drops the residue.
    let skip_margin = 0.25;
    let fps = project.frame_rate.max(1.0);
    let mut skip_within_first = 0.0;
    let mut cut_edit_time = 0.0;
    if time > 1.0 {
        let mut starts = Vec::with_capacity(segments.len());
        let mut cursor = 0.0;
        for segment in &segments {
            starts.push(cursor);
            cursor += match segment {
                Segment::Clip { clip, .. } => clip.duration,
                Segment::Gap(duration) => *duration,
            };
        }
        let target = (time - skip_margin).max(0.0);
        let mut first_kept = 0usize;
        for (index, start) in starts.iter().enumerate() {
            if *start <= target {
                first_kept = index;
            }
        }
        // the transition at the dropped boundary blends into the head of the
        // first kept segment — skipping is only content-exact when the cut
        // point sits past that blend region
        let boundary_clear = match &segments[first_kept] {
            Segment::Clip { .. } | Segment::Gap(_) => {
                if first_kept == 0 {
                    true
                } else {
                    let incoming = match &segments[first_kept - 1] {
                        Segment::Clip { clip, .. } => clip
                            .transition_out
                            .as_ref()
                            .map(|transition| transition.incoming_handle())
                            .unwrap_or(0.0),
                        Segment::Gap(_) => 0.0,
                    };
                    target >= starts[first_kept] + incoming
                }
            }
        };
        let first_simple = match &segments[first_kept] {
            Segment::Clip { clip, .. } => {
                clip.speed == 1.0
                    && !clip.reverse
                    && !clip.loop_source
                    && clip.freeze_frame.is_none()
                    && !clip.keyframes.iter().any(|track| track.property.starts_with("speed"))
            }
            Segment::Gap(_) => true,
        };
        if first_kept > 0 && boundary_clear && first_simple {
            // whole-segment skip only: the first kept segment plays from its
            // own start — partial input seeking interacts with transition
            // handle padding in ways that measurably misalign the stream.
            // the segment's incoming handle frames still lead the emission,
            // so the stream honestly starts before the segment boundary
            skip_within_first = 0.0;
            // the first kept segment still emits its incoming-handle frames
            // at the head — positions in the chain are anchored there, not
            // at the segment boundary
            let leading_handle = match &segments[first_kept] {
                Segment::Clip { pre_extension, .. } => *pre_extension,
                Segment::Gap(_) => 0.0,
            };
            cut_edit_time = (starts[first_kept] - leading_handle).max(0.0);
            segments.drain(..first_kept);
        }
    }
    // no filter-side trimming at all: the stream honestly starts at the cut
    // point and the consumer simply never picks frames before the playhead.
    // the skip margin (fractions of a second) is the only wasted decode —
    // trim/select in the concat output measurably misalign because pts there
    // are not edit-timeline units
    let stream_start_time = cut_edit_time;
    let _ = fps;

    let mut filters = Vec::new();
    let mut concat_inputs = Vec::new();
    for (index, segment) in segments.iter().enumerate() {
        let label = format!("ps{index}");
        match segment {
            Segment::Gap(duration) => {
                let duration = if index == 0 {
                    (*duration - skip_within_first).max(0.05)
                } else {
                    *duration
                };
                args.extend([
                    "-f".into(),
                    "lavfi".into(),
                    "-i".into(),
                    format!(
                        "color=c={}:s={}x{}:r={}:d={}",
                        project.canvas.background,
                        project.canvas.width,
                        project.canvas.height,
                        format_number(project.frame_rate),
                        format_number(duration)
                    ),
                ]);
                filters.push(format!(
                    "[{index}:v]fps={},format={}[{}]",
                    format_number(project.frame_rate),
                    config.pixel_format,
                    label
                ));
            }
            Segment::Clip {
                clip,
                pre_extension,
                post_extension,
            } => {
                let timing = clip_handle_timing(clip, *pre_extension, *post_extension);
                let skip = if index == 0 { skip_within_first } else { 0.0 };
                // handles stay intact even on the first kept segment: the
                // filter chain derives its keyframe time origin from the
                // pre-extension, so stripping it shifts every animation phase
                let (input_start, input_duration, missing_pre, pre_ext) = (
                    timing.actual_source_start + skip,
                    (timing.source_duration - skip).max(0.05),
                    timing.missing_pre_seconds,
                    *pre_extension,
                );
                match clip.asset.media_type {
                    crate::model::AssetType::Image => {
                        args.extend([
                            "-loop".into(),
                            "1".into(),
                            "-t".into(),
                            format_time(input_duration.max(0.05)),
                            "-i".into(),
                            preview_input_path(clip),
                        ]);
                    }
                    _ => {
                        args.extend([
                            "-ss".into(),
                            format_time(input_start),
                            "-t".into(),
                            format_time(input_duration.max(0.05)),
                            "-i".into(),
                            preview_input_path(clip),
                        ]);
                    }
                }
                filters.push(format!(
                    "[{index}:v]{},setpts=PTS-STARTPTS[{}]",
                    padded_video_filter(
                        project,
                        clip,
                        config,
                        missing_pre,
                        timing.missing_post_seconds,
                        pre_ext,
                        *post_extension,
                    ),
                    label
                ));
            }
        }
        concat_inputs.push(format!("[{label}]"));
    }
    let visual_layers = collect_visual_layers(project);
    let overlay_clips: Vec<&Clip> = visual_layers
        .iter()
        .filter(|layer| layer.kind == VisualLayerKind::Media)
        .map(|layer| layer.clip)
        .collect();
    let first_overlay_input = segments.len();
    for clip in &overlay_clips {
        match clip.asset.media_type {
            crate::model::AssetType::Image => {
                args.extend([
                    "-loop".into(),
                    "1".into(),
                    "-t".into(),
                    format_time(clip.duration),
                    "-i".into(),
                    preview_input_path(clip),
                ]);
            }
            _ => {
                args.extend([
                    "-ss".into(),
                    format_time(clip.source_in),
                    "-t".into(),
                    format_time(clip.source_duration()),
                    "-i".into(),
                    preview_input_path(clip),
                ]);
            }
        }
    }
    let has_transitions = segments.iter().any(
        |segment| matches!(segment, Segment::Clip { clip, .. } if clip.transition_out.is_some()),
    );
    if has_transitions {
        let mut current = "ps0".to_string();
        let mut current_duration = match segments.first() {
            Some(Segment::Clip { clip, pre_extension, .. }) => {
                // positions in the chain are anchored at the first segment's
                // leading handle, so the outgoing stream length includes it
                (clip.duration + pre_extension - skip_within_first).max(0.05)
            }
            Some(Segment::Gap(duration)) => *duration,
            None => 0.0,
        };
        for index in 1..segments.len() {
            let next_label = format!("ps{index}");
            let output_label = format!("ptx{index}");
            let next_duration = match &segments[index] {
                Segment::Clip { clip, .. } => clip.duration,
                Segment::Gap(duration) => *duration,
            };
            let transition = match &segments[index - 1] {
                Segment::Clip { clip, .. } => clip.transition_out.as_ref(),
                Segment::Gap(_) => None,
            };
            if let Some(transition) = transition {
                let duration = transition.duration.min(current_duration).max(0.01);
                let offset = transition.offset_within_outgoing(current_duration);
                filters.push(format!(
                    "[{current}][{next_label}]xfade=transition={}:duration={}:offset={}[{output_label}]",
                    xfade_transition_name(transition),
                    format_number(duration),
                    format_number(offset),
                ));
                current_duration += next_duration;
            } else {
                filters.push(format!(
                    "[{current}][{next_label}]concat=n=2:v=1:a=0[{output_label}]"
                ));
                current_duration += next_duration;
            }
            current = output_label;
        }
        filters.push(format!("[{current}]format=rgba[pcat]"));
    } else {
        filters.push(format!(
            "{}concat=n={}:v=1:a=0[pcat]",
            concat_inputs.join(""),
            segments.len()
        ));
    }
    if cut_edit_time > 0.0 {
        filters.push(format!(
            "[pcat]setpts='PTS+{}/TB',format=rgba[pbase]",
            format_number(cut_edit_time)
        ));
    } else {
        filters.push("[pcat]format=rgba[pbase]".to_string());
    }
    let visual_output = append_visual_composite_filters(
        project,
        &mut filters,
        "pbase".into(),
        &visual_layers,
        first_overlay_input,
        config,
    );
    // zero-base the output timestamps before the muxer: the edit-unit pts
    // shift needed for overlay compositing leaves a gap before the first
    // frame, and the rawvideo muxer fills gaps with clones of the first
    // frame — freezing the head of the stream and shifting every position.
    // content order is unaffected; frame indices are positional here anyway
    if (config.preview_scale - 1.0).abs() > 0.000_001 {
        let scale = config.preview_scale.clamp(0.1, 1.0);
        filters.push(format!(
            "[{visual_output}]scale='trunc(iw*{})/2*2':'trunc(ih*{})/2*2',setpts=PTS-STARTPTS,format=rgba[pout]",
            format_number(scale),
            format_number(scale)
        ));
    } else {
        filters.push(format!("[{visual_output}]setpts=PTS-STARTPTS,format=rgba[pout]"));
    }
    args.extend([
        "-filter_complex".into(),
        filters.join(";"),
        "-map".into(),
        "[pout]".into(),
        "-an".into(),
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "rgba".into(),
        "pipe:1".into(),
    ]);

    if std::env::var_os("STREAM_TRACE").is_some() {
        eprintln!("streamcmd: {}", args.join(" "));
    }
    let mut child = Command::new("ffmpeg")
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(ExportError::Spawn)?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| ExportError::InvalidInput("failed to open preview decoder stdout".into()))?;
    let child = Arc::new(Mutex::new(child));
    let thread_child = Arc::clone(&child);
    let (sender, receiver) = mpsc::sync_channel(12);
    let width = ((project.canvas.width as f64) * config.preview_scale.clamp(0.1, 1.0))
        .round()
        .max(2.0) as u32
        & !1;
    let height = ((project.canvas.height as f64) * config.preview_scale.clamp(0.1, 1.0))
        .round()
        .max(2.0) as u32
        & !1;
    std::thread::spawn(move || {
        let frame_size = width as usize * height as usize * 4;
        let mut frame_index = 0u64;
        loop {
            let mut frame = vec![0u8; frame_size];
            if stdout.read_exact(&mut frame).is_err() {
                break;
            }
            if sender.send((frame_index, frame)).is_err() {
                if let Ok(mut child) = thread_child.lock() {
                    let _ = child.kill();
                }
                break;
            }
            frame_index += 1;
        }
    });
    Ok(Some(PreviewStream {
        receiver,
        child,
        width,
        height,
        frame_rate: project.frame_rate,
        start_time: stream_start_time,
    }))
}

/// Renders one approximately composited RGB frame as a binary PPM image.
///
/// This is a lightweight preview path: it samples source media near the target
/// time and applies static transforms/effects/text, but does not evaluate
/// animated keyframes or perform audio rendering.
pub fn render_preview_ppm(
    project: &Project,
    time: f64,
    config: &ExportConfig,
) -> Result<Vec<u8>, ExportError> {
    let expanded;
    let project = if project
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter())
        .any(|clip| clip.freeze_frame.is_some())
    {
        expanded = expand_freeze_frames(project);
        &expanded
    } else {
        project
    };
    project.validate()?;
    if !time.is_finite() || time < 0.0 {
        return Err(ExportError::InvalidInput(
            "preview time must be finite and non-negative".into(),
        ));
    }

    let active_primary = project.primary_video_track().and_then(|track| {
        track
            .clips
            .iter()
            .find(|clip| clip.enabled && clip.timeline_start <= time && time < clip.end())
            .cloned()
    });
    // Single-frame preview must render transitions too: inside a transition
    // window both the outgoing and incoming clips are active and the incoming
    // one crossfades over the outgoing one with the transition progress.
    let active_transition = project.primary_video_track().and_then(|track| {
        let mut ordered: Vec<&Clip> = track.clips.iter().filter(|clip| clip.enabled).collect();
        ordered.sort_by(|a, b| {
            a.timeline_start
                .partial_cmp(&b.timeline_start)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for pair in ordered.windows(2) {
            let outgoing = pair[0];
            let incoming = pair[1];
            let Some(transition) = outgoing.transition_out.as_ref() else {
                continue;
            };
            let boundary = outgoing.end().min(incoming.timeline_start.max(outgoing.end()));
            let start = boundary - transition.outgoing_handle();
            let end = boundary + transition.incoming_handle();
            if time >= start && time < end {
                return Some((outgoing.clone(), incoming.clone(), (time - start) / (end - start).max(0.000_001)));
            }
        }
        None
    });
    let active_layers: Vec<VisualLayer> = collect_visual_layers(project)
        .into_iter()
        .filter(|layer| {
            let (window_start, window_end) = match layer.transition_envelope {
                Some((start, end, outgoing)) => (
                    if outgoing {
                        layer.clip.timeline_start
                    } else {
                        layer.clip.timeline_start.min(start)
                    },
                    if outgoing {
                        layer.clip.end().max(end)
                    } else {
                        layer.clip.end()
                    },
                ),
                None => (layer.clip.timeline_start, layer.clip.end()),
            };
            window_start <= time && time < window_end
        })
        .collect();

    let mut args = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-f".into(),
        "lavfi".into(),
        "-t".into(),
        "0.2".into(),
        "-i".into(),
        format!(
            "color=c=black:s={}x{}:r={}",
            project.canvas.width,
            project.canvas.height,
            format_number(project.frame_rate)
        ),
    ];
    let mut media_inputs = Vec::new();
    if let Some((outgoing, incoming, _)) = &active_transition {
        // once the playhead passes the cut point the outgoing clip would have
        // to be decoded at or beyond its end, where inputs yield a frame or
        // two at most and ffmpeg's overlay frame-sync can flush the composite
        // entirely. Flip the stack instead: the incoming clip — which always
        // has plenty of media ahead — becomes the base, and the outgoing clip
        // overlays it with inverted alpha; for opaque full-frame clips this
        // is mathematically the same crossfade.
        let flip = time >= incoming.timeline_start;
        let (base_clip, overlay_clip) = if flip {
            (incoming.clone(), outgoing.clone())
        } else {
            (outgoing.clone(), incoming.clone())
        };
        media_inputs.push((base_clip, true));
        if !media_inputs.iter().any(|(clip, _)| clip.id == overlay_clip.id) {
            media_inputs.push((overlay_clip, false));
        }
    } else if let Some(clip) = active_primary {
        media_inputs.push((clip, true));
    }
    for layer in active_layers
        .iter()
        .filter(|layer| layer.kind == VisualLayerKind::Media)
    {
        media_inputs.push((layer.clip.clone(), false));
    }
    for (clip, _) in &media_inputs {
        match clip.asset.media_type {
            crate::model::AssetType::Generated => {
                // solid-color clips have no file to open — synthesize the
                // frame source or ffmpeg fails on the empty path
                args.extend([
                    "-f".into(),
                    "lavfi".into(),
                    "-t".into(),
                    "0.2".into(),
                    "-i".into(),
                    format!(
                        "color=c={}:s={}x{}:r={}",
                        sanitize_color(clip.color.as_deref().unwrap_or("black"), "black"),
                        project.canvas.width,
                        project.canvas.height,
                        format_number(project.frame_rate)
                    ),
                ]);
            }
            crate::model::AssetType::Image => {
                args.extend([
                    "-loop".into(),
                    "1".into(),
                    "-t".into(),
                    "0.2".into(),
                    "-i".into(),
                    preview_input_path(clip),
                ]);
            }
            _ => {
                let local_time = (time - clip.timeline_start).max(0.0);
                let elapsed = crate::animation::speed_ramp_source_offset(clip, local_time);
                // clamp inside the clip's outermost frames: seeking exactly
                // to the source out-point decodes zero frames. The margin is
                // a full frame plus a hair because accurate-seek discards any
                // frame whose pts is before the seek point — landing inside
                // the final frame still loses it, only landing before its
                // start keeps it
                let frame_margin = 1.0 / project.frame_rate.max(1.0) + 0.002;
                let source_time = if clip.reverse {
                    (clip.source_out() - elapsed).max(clip.source_in + frame_margin)
                } else {
                    (clip.source_in + elapsed).min(clip.source_out() - frame_margin)
                };
                let source_time = source_time.max(0.0);
                let input = preview_compound_source(clip, project)
                    .unwrap_or_else(|| preview_input_path(clip));
                args.extend([
                    "-ss".into(),
                    format_time(source_time),
                    "-t".into(),
                    "0.2".into(),
                    "-i".into(),
                    input,
                ]);
            }
        }
    }

    let mut parts = Vec::new();
    let mut current = "base".to_string();
    if let Some((index, (_, _))) = media_inputs
        .iter()
        .enumerate()
        .find(|(_, (_, is_primary))| *is_primary)
    {
        let input_index = index + 1;
        let clip = &media_inputs[index].0;
        // stream-time-dependent fades cannot evaluate against the zeroed
        // timestamps of single-frame preview; strip them from the chain and
        // bake the gain into the alpha channel instead
        let local_time = time - clip.timeline_start;
        let fade_gain = fade_gain_at(clip, local_time);
        let unfaded;
        let clip = if fade_gain < 1.0
            || clip
                .keyframes
                .iter()
                .any(|track| track.property.starts_with("effect."))
            || clip
                .effects
                .iter()
                .any(|effect| matches!(effect.kind, EffectKind::FadeIn | EffectKind::FadeOut))
        {
            unfaded = {
                let mut proxy = bake_keyframed_effects(clip, local_time);
                proxy
                    .effects
                    .retain(|effect| !matches!(effect.kind, EffectKind::FadeIn | EffectKind::FadeOut));
                proxy
            };
            &unfaded
        } else {
            clip
        };
        let chain = video_filter_chain_preview(project, clip, config);
        let chain = if clip.reverse {
            chain.replacen("reverse,", "", 1)
        } else {
            chain
        };
        // the base layer has nothing beneath it, so the fade must darken
        // the pixels themselves (ffmpeg fade semantics), not just alpha
        // keep-alive padding: near-EOF inputs decode a single frame, and
        // ffmpeg 4.4's overlay frame-sync can then flush zero composited
        // frames. Black padding after the real frames is harmless because
        // preview only consumes the first composited frame — unlike clone
        // padding it also cannot crash on few-frame inputs.
        parts.push(format!(
            "[{input_index}:v]tpad=stop_mode=add:stop=8,{chain},format=rgba,colorchannelmixer=rr={0}:gg={0}:bb={0}[base]",
            format_number(fade_gain)
        ));
    } else {
        parts.push("[0:v]format=rgba[base]".to_string());
    }

    if let Some((outgoing_transition, incoming, progress)) = &active_transition
        && let Some((media_index, _)) = media_inputs
            .iter()
            .enumerate()
            .find(|(_, (candidate, is_primary))| {
                let overlay_id = if time >= incoming.timeline_start {
                    &outgoing_transition.id
                } else {
                    &incoming.id
                };
                !*is_primary && candidate.id == *overlay_id
            })
    {
            let flip = time >= incoming.timeline_start;
            let input_index = media_index + 1;
            let overlay_source = if flip { outgoing_transition } else { incoming };
            let incoming_local = time - overlay_source.timeline_start;
            let incoming_fade = fade_gain_at(overlay_source, incoming_local);
            let unfaded_incoming;
            let incoming = if overlay_source
                .effects
                .iter()
                .any(|effect| matches!(effect.kind, EffectKind::FadeIn | EffectKind::FadeOut))
                || overlay_source
                    .keyframes
                    .iter()
                    .any(|track| track.property.starts_with("effect."))
            {
                unfaded_incoming = {
                    let mut proxy = bake_keyframed_effects(overlay_source, incoming_local);
                    proxy
                        .effects
                        .retain(|effect| !matches!(effect.kind, EffectKind::FadeIn | EffectKind::FadeOut));
                    proxy
                };
                &unfaded_incoming
            } else {
                overlay_source
            };
            let chain = video_filter_chain_preview(project, incoming, config);
            let chain = if incoming.reverse {
                chain.replacen("reverse,", "", 1)
            } else {
                chain
            };
            let envelope = if flip {
                1.0 - progress.clamp(0.0, 1.0)
            } else {
                progress.clamp(0.0, 1.0)
            };
            let alpha = format_number((envelope * incoming_fade).clamp(0.0, 1.0));
            parts.push(format!(
                "[{input_index}:v]tpad=stop_mode=add:stop=8,{chain},format=rgba,colorchannelmixer=aa={alpha}[transitionin]"
            ));
            parts.push(format!(
                // pass keeps emitting the base when the secondary stream is
                // shorter; ffmpeg 4.4's default action can flush the output
                // with zero composited frames when the primary input ends
                // exactly at the transition boundary
                "[{current}][transitionin]overlay=0:0:eof_action=pass[transitionmix]"
            ));
            current = "transitionmix".to_string();
    }
    for (visual_index, layer) in active_layers.into_iter().enumerate() {
        let clip = layer.clip;
        let layer_envelope = layer.transition_envelope;
        match layer.kind {
            VisualLayerKind::Media => {
                let Some((media_index, _)) = media_inputs
                    .iter()
                    .enumerate()
                    .find(|(_, (candidate, is_primary))| !*is_primary && candidate.id == clip.id)
                else {
                    continue;
                };
                push_preview_media_layer(
                    project,
                    time,
                    &mut parts,
                    &mut current,
                    media_index + 1,
                    visual_index,
                    clip,
                    config,
                    layer_envelope,
                );
            }
            VisualLayerKind::Text => {
                push_preview_text_layer(project, time, &mut parts, &mut current, visual_index, clip);
            }
            VisualLayerKind::Adjustment => {
                push_preview_adjustment_layer(
                    &mut parts,
                    &mut current,
                    visual_index,
                    clip,
                    project,
                );
            }
        }
    }

    let final_filter = if (config.preview_scale - 1.0).abs() > 0.000_001 {
        let scale = config.preview_scale.clamp(0.1, 1.0);
        format!(
            "format=rgb24,scale='max(2,trunc(iw*{})/2*2)':'max(2,trunc(ih*{})/2*2)'",
            format_number(scale),
            format_number(scale)
        )
    } else {
        "format=rgb24".to_string()
    };
    parts.push(format!("[{current}]{final_filter}[pvfinal]"));
    args.extend([
        "-filter_complex".into(),
        parts.join(";"),
        "-map".into(),
        "[pvfinal]".into(),
        "-frames:v".into(),
        "1".into(),
        "-f".into(),
        "image2pipe".into(),
        "-vcodec".into(),
        "ppm".into(),
        "pipe:1".into(),
    ]);
    let output = Command::new("ffmpeg")
        .args(&args)
        .output()
        .map_err(ExportError::Spawn)?;
    if !output.status.success() {
        return Err(ExportError::Ffmpeg {
            context: "composited preview".into(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(output.stdout)
}

fn rotation_anchor_prefilter(clip: &Clip) -> Option<String> {
    let rotation_animated = clip
        .keyframes
        .iter()
        .any(|track| track.property == "transform.rotation_degrees" && !track.points.is_empty());
    if !rotation_animated && clip.transform.rotation_degrees.abs() <= 0.000_001 {
        return None;
    }
    let anchor_x = clip.transform.anchor_x;
    let anchor_y = clip.transform.anchor_y;
    if (anchor_x - 0.5).abs() <= 0.000_001 && (anchor_y - 0.5).abs() <= 0.000_001 {
        return None;
    }
    Some(format!(
        "pad=w='2*max(iw*{ax},iw*(1-{ax}))':h='2*max(ih*{ay},ih*(1-{ay}))':x='max(iw-2*iw*{ax},0)':y='max(ih-2*ih*{ay},0)':color=black@0:eval=frame",
        ax = format_number(anchor_x),
        ay = format_number(anchor_y),
    ))
}

#[allow(clippy::too_many_arguments)]
/// FadeIn/FadeOut gain at a clip-local time, evaluated in Rust. The ffmpeg
/// fade filter keys off stream timestamps, which preview zeroes out when it
/// extracts single frames — so preview must bake the gain into opacity and
/// keep the fade filters out of the graph.
/// Stream-time-dependent keyframe expressions cannot evaluate against the
/// zeroed timestamps of single-frame preview extraction, so preview bakes
/// every `effect.*` keyframe track to its constant value at the requested
/// local time and drops the track, turning time expressions into constants.
fn bake_keyframed_effects(clip: &Clip, local_time: f64) -> Clip {
    let mut baked = clip.clone();
    let tracks: Vec<(String, f64)> = clip
        .keyframes
        .iter()
        .filter(|track| track.property.starts_with("effect."))
        .filter_map(|track| {
            crate::animation::sample_keyframes(&track.points, local_time)
                .map(|value| (track.property.clone(), value))
        })
        .collect();
    if tracks.is_empty() {
        return baked;
    }
    for (property, value) in &tracks {
        let mut segments = property.splitn(3, '.');
        let _ = segments.next();
        let Some(effect_name) = segments.next() else { continue };
        let Some(parameter) = segments.next() else { continue };
        for effect in baked.effects.iter_mut() {
            let kind_name = serde_json::to_value(&effect.kind)
                .ok()
                .and_then(|value| value.as_str().map(str::to_owned));
            if kind_name.as_deref() == Some(effect_name) {
                effect.params[parameter] = serde_json::json!(value);
            }
        }
    }
    baked
        .keyframes
        .retain(|track| !track.property.starts_with("effect."));
    baked
}

fn fade_gain_at(clip: &Clip, local_time: f64) -> f64 {
    let mut gain = 1.0;
    for effect in clip.effects.iter().filter(|effect| effect.enabled) {
        match effect.kind {
            EffectKind::FadeIn => {
                let duration = effect
                    .params
                    .get("duration")
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.5)
                    .clamp(0.01, clip.duration.max(0.01));
                gain *= (local_time / duration).clamp(0.0, 1.0);
            }
            EffectKind::FadeOut => {
                let duration = effect
                    .params
                    .get("duration")
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.5)
                    .clamp(0.01, clip.duration.max(0.01));
                gain *= ((clip.duration - local_time) / duration).clamp(0.0, 1.0);
            }
            _ => {}
        }
    }
    gain
}

/// effect_filters variant for single-frame preview: FadeIn/FadeOut are
/// time-based and meaningless against zeroed stream timestamps, so they are
/// stripped here and re-applied as baked opacity via fade_gain_at.
fn preview_effect_filters(clip: &Clip, time_origin: f64, frame_rate: f64) -> Vec<String> {
    if !clip
        .effects
        .iter()
        .any(|effect| effect.enabled && matches!(effect.kind, EffectKind::FadeIn | EffectKind::FadeOut))
    {
        return effect_filters(clip, time_origin, frame_rate);
    }
    let mut proxy = clip.clone();
    proxy
        .effects
        .retain(|effect| !matches!(effect.kind, EffectKind::FadeIn | EffectKind::FadeOut));
    effect_filters(&proxy, time_origin, frame_rate)
}

fn push_preview_media_layer(
    project: &Project,
    time: f64,
    parts: &mut Vec<String>,
    current: &mut String,
    input_index: usize,
    index: usize,
    clip: &Clip,
    config: &ExportConfig,
    transition_envelope: Option<(f64, f64, bool)>,
) {
    let overlay_label = format!("pov{index}");
    let output_label = format!("pvout{index}");
    let local_time = time - clip.timeline_start;
    let baked_clip;
    let clip = if clip
        .keyframes
        .iter()
        .any(|track| track.property.starts_with("effect."))
    {
        baked_clip = bake_keyframed_effects(clip, local_time);
        &baked_clip
    } else {
        clip
    };
    let scale_x = animated_property(
        clip,
        "transform.scale_x",
        local_time,
        clip.transform.scale_x,
    )
    .max(0.001);
    let scale_y = animated_property(
        clip,
        "transform.scale_y",
        local_time,
        clip.transform.scale_y,
    )
    .max(0.001);
    let envelope_opacity = match transition_envelope {
        Some((start, end, outgoing)) => {
            let progress = ((time - start) / (end - start).max(0.000_001)).clamp(0.0, 1.0);
            if outgoing { 1.0 - progress } else { progress }
        }
        None => 1.0,
    };
    let opacity = (animated_property(clip, "opacity", local_time, clip.opacity)
        * envelope_opacity
        * fade_gain_at(clip, local_time))
        .clamp(0.0, 1.0);
    let x = animated_property(clip, "transform.x", local_time, clip.transform.x);
    let y = animated_property(clip, "transform.y", local_time, clip.transform.y);
    let rotation_degrees = animated_property(
        clip,
        "transform.rotation_degrees",
        local_time,
        clip.transform.rotation_degrees,
    );
    let rotation_anchor_pad = rotation_anchor_prefilter(clip);
    let rotation = if rotation_degrees.abs() > 0.000_001 {
        // alpha must exist before rotate/pad or the transparent corners
        // decode back as opaque black
        format!(
            "format=rgba,{}rotate={}:c=none,",
            rotation_anchor_pad
                .as_ref()
                .map(|filter| format!("{filter},"))
                .unwrap_or_default(),
            format_number(rotation_degrees.to_radians())
        )
    } else {
        String::new()
    };
    let position_anchor_x = if rotation_anchor_pad.is_some() {
        0.5
    } else {
        clip.transform.anchor_x
    };
    let position_anchor_y = if rotation_anchor_pad.is_some() {
        0.5
    } else {
        clip.transform.anchor_y
    };
    let mut overlay_prefilters = Vec::new();
    if let Some(color) = input_color_normalize_filter(clip, config) {
        overlay_prefilters.push(color);
    }
    if let Some(crop) = animated_crop_filter(clip, project.frame_rate) {
        overlay_prefilters.push(crop);
    }
    if let Some(mask) = mask_filter(clip, false, time - clip.timeline_start) {
        overlay_prefilters.push(mask);
    }
    overlay_prefilters.extend(preview_effect_filters(
        clip,
        time - clip.timeline_start,
        project.frame_rate,
    ));
    if clip.transform.flip_horizontal {
        overlay_prefilters.push("hflip".into());
    }
    if clip.transform.flip_vertical {
        overlay_prefilters.push("vflip".into());
    }
    let prefilter = if overlay_prefilters.is_empty() {
        rotation.clone()
    } else {
        format!("{},{}", overlay_prefilters.join(","), rotation)
    };
    parts.push(format!(
            "[{input_index}:v]tpad=stop_mode=add:stop=8,{}scale='trunc(iw*{})/2*2':'trunc(ih*{})/2*2',fps={},setpts=PTS-STARTPTS,format=rgba,colorchannelmixer=aa={}[{}]",
            prefilter,
            format_number(scale_x),
            format_number(scale_y),
            format_number(project.frame_rate),
            format_number(opacity),
            overlay_label
        ));
    if clip.blend_mode == BlendMode::Normal {
        parts.push(format!(
            "[{}][{}]overlay=x=(W-w)/2+{}+(0.5-{})*w:y=(H-h)/2+{}+(0.5-{})*h:shortest=1[{}]",
            current,
            overlay_label,
            format_number(x),
            format_number(position_anchor_x),
            format_number(y),
            format_number(position_anchor_y),
            output_label
        ));
    } else {
        let blend_base = format!("pbb{index}");
        let canvas_base = format!("pbc{index}");
        let final_base = format!("pbf{index}");
        let canvas = format!("pcanvas{index}");
        let positioned = format!("ppos{index}");
        let positioned_a = format!("pposa{index}");
        let positioned_b = format!("pposb{index}");
        let alpha = format!("palpha{index}");
        let blended = format!("pblend{index}");
        let blend_rgb = format!("pblendrgb{index}");
        let masked = format!("pmasked{index}");
        parts.push(format!(
            "[{}]split=3[{}][{}][{}]",
            current, blend_base, canvas_base, final_base
        ));
        parts.push(format!(
            "[{}]format=rgba,colorchannelmixer=aa=0[{}]",
            canvas_base, canvas
        ));
        parts.push(format!(
            "[{}][{}]overlay=x=(W-w)/2+{}+(0.5-{})*w:y=(H-h)/2+{}+(0.5-{})*h:shortest=1[{}]",
            canvas,
            overlay_label,
            format_number(x),
            format_number(position_anchor_x),
            format_number(y),
            format_number(position_anchor_y),
            positioned
        ));
        parts.push(format!(
            "[{}]format=rgba,split=2[{}][{}]",
            positioned, positioned_a, positioned_b
        ));
        // ffmpeg's blend corrupts RGB when the top input carries alpha
        // (measured: screen of red+green through an alpha pipeline went
        // purple) — the alpha reconstruction downstream discards those
        // pixels anyway, so strip it before blending
        parts.push(format!(
            "[{}]colorchannelmixer=aa=1[{}opq]",
            positioned_a, positioned_a
        ));
        parts.push(format!("[{}]format=rgba[{}bf]", blend_base, blend_base));
        parts.push(format!(
            "[{}bf][{}opq]blend=all_mode={}:all_opacity=1[{}]",
            blend_base,
            positioned_a,
            ffmpeg_blend_mode(clip.blend_mode),
            blended
        ));
        parts.push(format!("[{}]extractplanes=a[{}]", positioned_b, alpha));
        parts.push(format!("[{}]format=rgb24[{}]", blended, blend_rgb));
        parts.push(format!("[{}][{}]alphamerge[{}]", blend_rgb, alpha, masked));
        parts.push(format!(
            "[{}][{}]overlay=0:0:shortest=1[{}]",
            final_base, masked, output_label
        ));
    }
    *current = output_label;
}

fn push_preview_text_layer(
    project: &Project,
    time: f64,
    parts: &mut Vec<String>,
    current: &mut String,
    index: usize,
    clip: &Clip,
) {
    let local_time_for_rotation = time - clip.timeline_start;
    let rotation = animated_property(
        clip,
        "transform.rotation_degrees",
        local_time_for_rotation,
        clip.transform.rotation_degrees,
    );
    let needs_mask_or_effects = clip.mask.is_some()
        || clip.effects.iter().any(|effect| effect.enabled)
        || clip.crop.left.abs() > 0.000_001
        || clip.crop.top.abs() > 0.000_001
        || clip.crop.right.abs() > 0.000_001
        || clip.crop.bottom.abs() > 0.000_001;
    if rotation.abs() > 0.000_001 || needs_mask_or_effects {
        // drawtext cannot rotate: rasterize the text centered onto a
        // transparent canvas, then rotate/scale/position it like any
        // other overlay layer so preview matches export
        let output_label = format!("pvtext{index}");
        let style = clip.text_style.clone().unwrap_or_default();
        let x = animated_property(clip, "transform.x", local_time_for_rotation, clip.transform.x);
        let y = animated_property(clip, "transform.y", local_time_for_rotation, clip.transform.y);
        let scale_x = animated_property(
            clip,
            "transform.scale_x",
            local_time_for_rotation,
            clip.transform.scale_x,
        )
        .max(0.01);
        let scale_y = animated_property(
            clip,
            "transform.scale_y",
            local_time_for_rotation,
            clip.transform.scale_y,
        )
        .max(0.01);
        let opacity = animated_property(clip, "opacity", local_time_for_rotation, clip.opacity)
            .clamp(0.0, 1.0);
        let content = clip
            .text_content
            .as_deref()
            .unwrap_or(clip.asset.path.as_str());
        let font_file = style
            .font_file
            .as_deref()
            .unwrap_or("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf");
        let src = format!("pvtsrc{index}");
        let fg = format!("pvtfg{index}");
        parts.push(format!(
            "color=c=black@0:size={}x{}:rate={},format=rgba,drawtext=fontfile={}:text='{}':fontsize={}:fontcolor={}:borderw={}:bordercolor={}:shadowx={}:shadowy={}:shadowcolor={}:box={}:boxcolor={}:boxborderw={}:line_spacing={}:x={}:y=(h-text_h)/2[{}]",
            project.canvas.width,
            project.canvas.height,
            format_number(project.frame_rate),
            escape_drawtext(font_file),
            escape_drawtext(content),
            format_number(style.font_size.clamp(8.0, 400.0)),
            sanitize_color(&style.color, "white"),
            format_number(style.border_width),
            sanitize_color(&style.border_color, "black@0.75"),
            format_number(style.shadow_x),
            format_number(style.shadow_y),
            sanitize_color(&style.shadow_color, "black@0.6"),
            if style.box_padding > 0.0 { 1 } else { 0 },
            sanitize_color(&style.background_color, "black@0"),
            format_number(style.box_padding),
            format_number(style.line_spacing),
            text_align_x_base(style.align),
            src
        ));
        let mask_segment = mask_filter_with_var(
            clip,
            false,
            clip.timeline_start,
            &format_number(time),
        )
        .map(|mask| format!(",{mask}"))
        .unwrap_or_default();
        // Crop and effect filters apply to the rasterized text before the
        // rotate/scale transform, mirroring the media-overlay prefilter
        // order — preview text now shows the same blur/pixelate/color
        // effects export produces instead of silently dropping them.
        let mut fx_input = src.clone();
        let mut prefilters: Vec<String> = Vec::new();
        if let Some(crop) = animated_crop_filter(clip, project.frame_rate) {
            prefilters.push(crop);
        }
        prefilters.extend(preview_effect_filters(
            clip,
            time - clip.timeline_start,
            project.frame_rate,
        ));
        if !prefilters.is_empty() {
            let fxout = format!("pvtfx{index}");
            parts.push(format!("[{fx_input}]{}[{}]", prefilters.join(","), fxout));
            fx_input = fxout;
        }
        parts.push(format!(
            "[{fx_input}]rotate='{}*PI/180':c=none,scale=w='max(2,trunc(iw*({})/2)*2)':h='max(2,trunc(ih*({})/2)*2)':eval=frame,format=rgba,geq=r='r(X,Y)':a='alpha(X,Y)*({})'{}[{}]",
            format_number(rotation),
            format_number(scale_x),
            format_number(scale_y),
            format_number(opacity),
            mask_segment,
            fg
        ));
        parts.push(format!(
            "[{}][{}]overlay=x='(W-w)/2+({})':y='(H-h)/2+({})'[{}]",
            current,
            fg,
            format_number(x),
            format_number(y),
            output_label
        ));
        *current = output_label;
        return;
    }
    let output_label = format!("pvtext{index}");
    let style = clip.text_style.clone().unwrap_or_default();
    let local_time = time - clip.timeline_start;
    let scale_x = animated_property(
        clip,
        "transform.scale_x",
        local_time,
        clip.transform.scale_x,
    )
    .max(0.1);
    let x = animated_property(clip, "transform.x", local_time, clip.transform.x);
    let y = animated_property(clip, "transform.y", local_time, clip.transform.y);
    let font_size = (style.font_size * scale_x).clamp(8.0, 400.0);
    let content = clip
        .text_content
        .as_deref()
        .unwrap_or(clip.asset.path.as_str());
    let escaped = escape_drawtext(content);
    let font_file = style
        .font_file
        .as_deref()
        .unwrap_or("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf");
    let font_file = escape_drawtext(font_file);
    let color = sanitize_color(&style.color, "white");
    let border_color = sanitize_color(&style.border_color, "black@0.75");
    let shadow_color = sanitize_color(&style.shadow_color, "black@0.6");
    let background_color = sanitize_color(&style.background_color, "black@0");
    parts.push(format!(
            "[{}]drawtext=fontfile={}:text='{}':fontsize={}:fontcolor={}:borderw={}:bordercolor={}:shadowx={}:shadowy={}:shadowcolor={}:box={}:boxcolor={}:boxborderw={}:line_spacing={}:x={}+{}:y=(h-text_h)/2+{}[{}]",
            current,
            font_file,
            escaped,
            format_number(font_size),
            color,
            format_number(style.border_width),
            border_color,
            format_number(style.shadow_x),
            format_number(style.shadow_y),
            shadow_color,
            if style.box_padding > 0.0 { 1 } else { 0 },
            background_color,
            format_number(style.box_padding),
            format_number(style.line_spacing),
            text_align_x_base(style.align),
            format_number(x),
            format_number(y),
            output_label
        ));
    *current = output_label;
}

fn push_preview_adjustment_layer(
    parts: &mut Vec<String>,
    current: &mut String,
    index: usize,
    clip: &Clip,
    project: &Project,
) {
    let filters = adjustment_effect_filters(clip, clip.timeline_start, project.frame_rate);
    if filters.is_empty() {
        return;
    }
    let output_label = format!("pvadjust{index}");
    let base_label = format!("pvadjbase{index}");
    let input_label = format!("pvadjin{index}");
    let adjusted_label = format!("pvadjout{index}");
    let opacity = 1.0 - clip.opacity.clamp(0.0, 1.0);
    parts.push(format!("[{current}]split[{base_label}][{input_label}]"));
    parts.push(format!(
        "[{input_label}]{}[{adjusted_label}]",
        filters.join(",")
    ));
    parts.push(format!(
        "[{base_label}][{adjusted_label}]blend=all_mode=normal:all_opacity={}[{output_label}]",
        format_number(opacity)
    ));
    *current = output_label;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VisualLayerKind {
    Media,
    Text,
    Adjustment,
}

struct VisualLayer<'a> {
    clip: &'a Clip,
    kind: VisualLayerKind,
    /// Opacity ramp for transitions between overlay clips on the same
    /// track: (window start, window end, is_outgoing). Primary-track
    /// transitions render through xfade instead.
    transition_envelope: Option<(f64, f64, bool)>,
}

fn collect_visual_layers(project: &Project) -> Vec<VisualLayer<'_>> {
    let primary_id = project.primary_video_track().map(|track| track.id.as_str());
    let mut layers = Vec::new();
    for track in &project.tracks {
        if !track.visible || Some(track.id.as_str()) == primary_id {
            continue;
        }
        if matches!(
            track.kind,
            crate::model::TrackKind::Video
                | crate::model::TrackKind::Sticker
                | crate::model::TrackKind::Text
                | crate::model::TrackKind::Adjustment
        ) {
            let ordered = track.ordered_clips();
            let envelopes: std::collections::HashMap<String, (f64, f64, bool)> = {
                let mut map = std::collections::HashMap::new();
                for pair in ordered.windows(2) {
                    let outgoing = pair[0];
                    let incoming = pair[1];
                    let Some(transition) = outgoing.transition_out.as_ref() else {
                        continue;
                    };
                    if !outgoing.enabled || !incoming.enabled {
                        continue;
                    }
                    let cut = incoming.timeline_start;
                    let start = cut - transition.incoming_handle();
                    let end = start + transition.duration.max(0.000_001);
                    map.insert(outgoing.id.clone(), (start, end, true));
                    map.insert(incoming.id.clone(), (start, end, false));
                }
                map
            };
            layers.extend(
                ordered
                    .into_iter()
                    .filter(|clip| clip.enabled)
                    .map(|clip| {
                        // Rendering is content-driven: a text or generated clip
                        // keeps its semantics even when the user drags it onto
                        // a differently-typed track.
                        let kind = match clip.asset.media_type {
                            crate::model::AssetType::Text => VisualLayerKind::Text,
                            crate::model::AssetType::Generated => VisualLayerKind::Adjustment,
                            _ => VisualLayerKind::Media,
                        };
                        let transition_envelope = envelopes.get(&clip.id).copied();
                        VisualLayer {
                            clip,
                            kind,
                            transition_envelope,
                        }
                    }),
            );
        }
    }
    layers
}


/// ffmpeg expression factor ramping overlay opacity across a transition
/// window: fades the outgoing clip out and the incoming clip in.
fn transition_envelope_expression(
    envelope: Option<(f64, f64, bool)>,
    time_var: &str,
) -> String {
    let Some((start, end, outgoing)) = envelope else {
        return "1".into();
    };
    let duration = (end - start).max(0.000_001);
    let progress = format!(
        "min(max(({time_var}-({}))/{},0),1)",
        format_number(start),
        format_number(duration)
    );
    if outgoing {
        // the outgoing clip stays fully opaque while the incoming one fades
        // in over it — attenuating both mid-fade lets the background bleed
        // through (measured: midpoint of red→green dissolve over blue showed
        // 25% background contamination)
        "1".into()
    } else {
        format!("({progress})")
    }
}

fn collect_audio_clips(project: &Project) -> Vec<(Clip, f64)> {
    let mut clips = Vec::new();
    let solo_active = project.tracks.iter().any(|track| track.solo);
    let primary_track_id = project.primary_video_track().map(|track| track.id.clone());
    for track in &project.tracks {
        let external_video_audio = track.kind == crate::model::TrackKind::Video
            && primary_track_id.as_deref() != Some(track.id.as_str());
        if track.muted
            || (solo_active && !track.solo)
            || (track.kind != crate::model::TrackKind::Audio && !external_video_audio)
        {
            continue;
        }
        clips.extend(
            track
                .ordered_clips()
                .into_iter()
                .filter(|clip| {
                    clip.enabled
                        && (clip.asset.media_type == crate::model::AssetType::Audio
                            || clip.asset.media_type == crate::model::AssetType::Video)
                })
                .map(|clip| {
                    let ducking = track.ducking.clamp(0.0, 1.0);
                    let mut clip = clip.clone();
                    if let Some(automation) = track.volume_keyframes.iter().find(|keyframes| {
                        keyframes.property == "track.volume" && !keyframes.points.is_empty()
                    }) {
                        clip.keyframes.push(automation.clone());
                    } else {
                        clip.volume *= track.volume;
                    }
                    (clip, ducking)
                }),
        );
    }
    clips.sort_by(|a, b| {
        a.0.timeline_start
            .partial_cmp(&b.0.timeline_start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    clips
}

fn text_layer_needs_input(clip: &Clip) -> bool {
    // the cheap direct-drawtext path cannot express masks, crop animation or
    // effects — anything beyond plain static text routes through the full
    // overlay input chain instead
    clip.transform.rotation_degrees.abs() > 0.000_001
        || clip.mask.is_some()
        || clip.crop.left.abs() > 0.000_001
        || clip.crop.top.abs() > 0.000_001
        || clip.crop.right.abs() > 0.000_001
        || clip.crop.bottom.abs() > 0.000_001
        || clip.effects.iter().any(|effect| effect.enabled)
        || clip.keyframes.iter().any(|track| {
            (track.property == "transform.rotation_degrees"
                || track.property.starts_with("mask.")
                || track.property.starts_with("crop."))
                && !track.points.is_empty()
        })
}

fn append_visual_composite_filters(
    project: &Project,
    parts: &mut Vec<String>,
    mut current: String,
    layers: &[VisualLayer<'_>],
    first_input_index: usize,
    config: &ExportConfig,
) -> String {
    let mut media_index = 0usize;
    for layer in layers {
        let clip = layer.clip;
        if layer.kind == VisualLayerKind::Adjustment {
            let output_label = format!("vadj{}", current);
            let filters = adjustment_effect_filters(clip, clip.timeline_start, project.frame_rate);
            if !filters.is_empty() {
                let base_label = format!("adjbase{}", current);
                let input_label = format!("adjin{}", current);
                let adjusted_label = format!("adjout{}", current);
                let opacity = 1.0 - clip.opacity.clamp(0.0, 1.0);
                parts.push(format!("[{current}]split[{base_label}][{input_label}]"));
                parts.push(format!(
                    "[{input_label}]{}[{adjusted_label}]",
                    filters.join(",")
                ));
                // blend mis-negotiates when the inputs disagree on pixel
                // format, and corrupts RGB when the top input carries alpha
                // — same treatment as the overlay blend path
                let base_fmt = format!("{base_label}f");
                let adj_fmt = format!("{adjusted_label}f");
                parts.push(format!("[{base_label}]format=rgba[{base_fmt}]"));
                // effects like pixelate run a downscale/upscale roundtrip
                // whose truncation loses a few pixels (1280 -> 1248); the
                // blend below demands matching sizes, so snap the adjusted
                // chain back to the canvas first
                parts.push(format!(
                    "[{adjusted_label}]scale={}:{},format=rgba,colorchannelmixer=aa=1[{adj_fmt}]",
                    project.canvas.width, project.canvas.height
                ));
                parts.push(format!(
                    "[{base_fmt}][{adj_fmt}]blend=all_mode=normal:all_opacity={}:enable='between(t,{},{})'[{}]",
                    format_number(opacity),
                    format_number(clip.timeline_start),
                    format_number(clip.end()),
                    output_label
                ));
                current = output_label;
            }
            continue;
        }
        if layer.kind == VisualLayerKind::Text && text_layer_needs_input(clip) {
            let index = media_index;
            media_index += 1;
            let input_index = first_input_index + index;
            let overlay_label = format!("ov{index}");
            let output_label = format!("vout{index}");
            let mut start = clip.timeline_start;
            let mut end = clip.end();
            if let Some((window_start, window_end, outgoing)) = layer.transition_envelope {
                if outgoing {
                    end = end.max(window_end);
                } else {
                    start = start.min(window_start);
                }
            }
            let style = clip.text_style.clone().unwrap_or_default();
            let content = clip
                .text_content
                .as_deref()
                .unwrap_or(clip.asset.path.as_str());
            let font_file = style
                .font_file
                .as_deref()
                .unwrap_or("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf");
            let scale_x_expression = format!(
                "max({},0.001)",
                keyframed_time_expression(clip, "transform.scale_x", clip.transform.scale_x, start,)
            );
            let scale_y_expression = format!(
                "max({},0.001)",
                keyframed_time_expression(clip, "transform.scale_y", clip.transform.scale_y, start,)
            );
            let rotation_expression = format!(
                "({})*3.141592653589793/180",
                keyframed_time_expression(
                    clip,
                    "transform.rotation_degrees",
                    clip.transform.rotation_degrees,
                    start,
                )
            );
            let envelope = transition_envelope_expression(layer.transition_envelope, "T");
            let opacity_expression = format!(
                "min(max(({})*({}),0),1)",
                keyframed_time_expression_with_var(clip, "opacity", clip.opacity, start, "T"),
                envelope
            );
            // the drawtext renders centered into the transparent layer; the
            // geometric chain (scale/rotate/position/alpha) then treats it
            // exactly like any other overlay input
            let drawtext_prefix = format!(
                "format=rgba,drawtext=fontfile={}:text='{}':fontsize={}:fontcolor={}:borderw={}:bordercolor={}:shadowx={}:shadowy={}:shadowcolor={}:box={}:boxcolor={}:boxborderw={}:line_spacing={}:x={}:y=(h-text_h)/2,",
                escape_drawtext(font_file),
                escape_drawtext(content),
                format_number(style.font_size.clamp(8.0, 400.0)),
                sanitize_color(&style.color, "white"),
                format_number(style.border_width),
                sanitize_color(&style.border_color, "black@0.75"),
                format_number(style.shadow_x),
                format_number(style.shadow_y),
                sanitize_color(&style.shadow_color, "black@0.6"),
                if style.box_padding > 0.0 { 1 } else { 0 },
                sanitize_color(&style.background_color, "black@0"),
                format_number(style.box_padding),
                format_number(style.line_spacing),
                text_align_x_base(style.align),
            );
            let text_mask_segment = mask_filter(clip, false, start)
                .map(|mask| format!(",{mask}"))
                .unwrap_or_default();
            let text_crop_segment = {
                let crop = &clip.crop;
                let has_crop = crop.left.abs() > 0.000_001
                    || crop.top.abs() > 0.000_001
                    || crop.right.abs() > 0.000_001
                    || crop.bottom.abs() > 0.000_001;
                let crop_keyframed = clip
                    .keyframes
                    .iter()
                    .any(|track| track.property.starts_with("crop.") && !track.points.is_empty());
                if has_crop && !crop_keyframed {
                    // the text layer is canvas-sized, so a static crop can be
                    // padded back to canvas dimensions at the crop offset —
                    // clipping in place instead of recentering. keyframed crop
                    // cannot clip in place on overlays (overlay positioning
                    // recenters the cropped layer); masks are the correct
                    // tool there — the typewriter preset relies on that
                    let width = (1.0 - crop.left - crop.right).max(0.01);
                    let height = (1.0 - crop.top - crop.bottom).max(0.01);
                    format!(
                        ",crop=w='iw*{}':h='ih*{}':x='iw*{}':y='ih*{}',pad={}:{}:x='iw*{}':y='ih*{}':color=black@0",
                        format_number(width),
                        format_number(height),
                        format_number(crop.left),
                        format_number(crop.top),
                        project.canvas.width,
                        project.canvas.height,
                        format_number(crop.left / width.max(0.01)),
                        format_number(crop.top / height.max(0.01)),
                    )
                } else {
                    String::new()
                }
            };
            let text_effects_segment = {
                let filters = effect_filters(clip, clip.timeline_start, project.frame_rate);
                if filters.is_empty() {
                    String::new()
                } else {
                    format!(",{}", filters.join(","))
                }
            };
            parts.push(format!(
            "[{input_index}:v]{}fps={},setpts=PTS+{}/TB,scale=w='trunc(iw*({})/2)*2':h='trunc(ih*({})/2)*2':eval=frame,rotate='{}':c=none,format=rgba{}{},geq=r='r(X,Y)':a='alpha(X,Y)*({})'{}[{}]",
            drawtext_prefix,
            format_number(project.frame_rate),
            format_number(start),
            scale_x_expression,
            scale_y_expression,
            rotation_expression,
            text_crop_segment,
            text_effects_segment,
            opacity_expression,
            text_mask_segment,
            overlay_label
        ));
            let x_expression = format!(
                "{}+(0.5-{})*w",
                keyframed_time_expression(clip, "transform.x", clip.transform.x, start),
                format_number(clip.transform.anchor_x)
            );
            let y_expression = format!(
                "{}+(0.5-{})*h",
                keyframed_time_expression(clip, "transform.y", clip.transform.y, start),
                format_number(clip.transform.anchor_y)
            );
            parts.push(format!(
                "[{}][{}]overlay=x='(W-w)/2+{}':y='(H-h)/2+{}':enable='between(t,{},{})'[{}]",
                current,
                overlay_label,
                x_expression,
                y_expression,
                format_number(start),
                format_number(end),
                output_label
            ));
            current = output_label;
        } else if layer.kind == VisualLayerKind::Text {
            let output_label = format!("vtext{}", current);
            let style = clip.text_style.clone().unwrap_or_default();
            let base_font_size =
                (style.font_size * clip.transform.scale_x.max(0.1)).clamp(8.0, 400.0);
            let scale_expression = keyframed_time_expression(
                clip,
                "transform.scale_x",
                clip.transform.scale_x,
                clip.timeline_start,
            );
            let font_size_expression = if clip
                .keyframes
                .iter()
                .any(|track| track.property == "transform.scale_x" && !track.points.is_empty())
            {
                format!("{}*({})", format_number(style.font_size), scale_expression)
            } else {
                format_number(base_font_size)
            };
            let envelope = transition_envelope_expression(layer.transition_envelope, "t");
            let opacity_expression = format!(
                "min(max(({})*({}),0),1)",
                keyframed_time_expression(clip, "opacity", clip.opacity, clip.timeline_start,),
                envelope
            );
            let content = clip
                .text_content
                .as_deref()
                .unwrap_or(clip.asset.path.as_str());
            let escaped = escape_drawtext(content);
            let font_file = style
                .font_file
                .as_deref()
                .unwrap_or("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf");
            let font_file = escape_drawtext(font_file);
            let color = sanitize_color(&style.color, "white");
            let border_color = sanitize_color(&style.border_color, "black@0.75");
            let shadow_color = sanitize_color(&style.shadow_color, "black@0.6");
            let background_color = sanitize_color(&style.background_color, "black@0");
            let x_expression = keyframed_time_expression(
                clip,
                "transform.x",
                clip.transform.x,
                clip.timeline_start,
            );
            let y_expression = keyframed_time_expression(
                clip,
                "transform.y",
                clip.transform.y,
                clip.timeline_start,
            );
            let mut text_window_start = clip.timeline_start;
            let mut text_window_end = clip.end();
            if let Some((window_start, window_end, outgoing)) = layer.transition_envelope {
                if outgoing {
                    text_window_end = text_window_end.max(window_end);
                } else {
                    text_window_start = text_window_start.min(window_start);
                }
            }
            parts.push(format!(
            "[{}]drawtext=fontfile={}:text='{}':fontsize='{}':fontcolor={}:borderw={}:bordercolor={}:shadowx={}:shadowy={}:shadowcolor={}:box={}:boxcolor={}:boxborderw={}:line_spacing={}:alpha='{}':x='{}+{}':y='(h-text_h)/2+{}':enable='between(t,{},{})'[{}]",
            current,
            font_file,
            escaped,
            font_size_expression,
            color,
            format_number(style.border_width),
            border_color,
            format_number(style.shadow_x),
            format_number(style.shadow_y),
            shadow_color,
            if style.box_padding > 0.0 { 1 } else { 0 },
            background_color,
            format_number(style.box_padding),
            format_number(style.line_spacing),
            opacity_expression,
            text_align_x_base(style.align),
            x_expression,
            y_expression,
            format_number(text_window_start),
            format_number(text_window_end),
            output_label
        ));
            current = output_label;
        } else {
            let index = media_index;
            media_index += 1;
            let input_index = first_input_index + index;
            let overlay_label = format!("ov{index}");
            let output_label = format!("vout{index}");
            let mut start = clip.timeline_start;
            let mut end = clip.end();
            // Overlay transitions need the clips visible through the whole
            // crossfade window, including the handle extension beyond each
            // clip's own timeline extent.
            if let Some((window_start, window_end, outgoing)) = layer.transition_envelope {
                if outgoing {
                    end = end.max(window_end);
                } else {
                    start = start.min(window_start);
                }
            }
            let scale_x_expression = format!(
                "max({},0.001)",
                keyframed_time_expression(clip, "transform.scale_x", clip.transform.scale_x, start,)
            );
            let scale_y_expression = format!(
                "max({},0.001)",
                keyframed_time_expression(clip, "transform.scale_y", clip.transform.scale_y, start,)
            );
            let rotation_expression = format!(
                "({})*3.141592653589793/180",
                keyframed_time_expression(
                    clip,
                    "transform.rotation_degrees",
                    clip.transform.rotation_degrees,
                    start,
                )
            );
            let envelope = transition_envelope_expression(layer.transition_envelope, "T");
            let opacity_expression = format!(
                "min(max(({})*({}),0),1)",
                keyframed_time_expression_with_var(clip, "opacity", clip.opacity, start, "T"),
                envelope
            );
            let mut effect_prefix = Vec::new();
            if let Some(color) = input_color_normalize_filter(clip, config) {
                effect_prefix.push(color);
            }
            if let Some(crop) = animated_crop_filter(clip, project.frame_rate) {
                effect_prefix.push(crop);
            }
            // static-mask fast path: when the mask shape never animates and
            // the clip is otherwise clean (no crop/effects/flips), rasterize
            // the coverage ONCE into a looped single-frame stream and merge
            // it with alphamerge instead of re-evaluating the geq coverage
            // expression per pixel per frame — measured 19x faster on the
            // masked-overlay hot path with identical output. restricted to
            // opaque codecs so replacing the alpha channel outright matches
            // the multiplicative semantics of the geq form exactly.
            let mask_animated = clip.keyframes.iter().any(|track| {
                track.property.starts_with("mask.") && !track.points.is_empty()
            });
            // effects and flips stay compatible with the fast path: in the
            // original chain the mask applies BEFORE them, and the
            // alphamerge restructure preserves exactly that position — only
            // crop (dimension-changing) must be absent
            let clip_clean = clip.crop.left.abs() < 0.000_001
                && clip.crop.top.abs() < 0.000_001
                && clip.crop.right.abs() < 0.000_001
                && clip.crop.bottom.abs() < 0.000_001
                && !clip.keyframes.iter().any(|track| {
                    track.property.starts_with("crop.") && !track.points.is_empty()
                });
            let codec_opaque = crate::media::probe_media_lenient(&clip.asset.path)
                .map(|info| {
                    info.video_codec
                        .as_deref()
                        .map(|codec| {
                            // alpha-capable codecs multiply against the
                            // input's own alpha — the alphamerge fast path
                            // would discard it, so those stay on geq
                            !matches!(
                                codec,
                                "qtrle" | "vp8" | "vp9" | "prores" | "prores_ks" | "ffv1" | "png"
                            )
                        })
                        .unwrap_or(false)
                })
                .unwrap_or(false);
            // alpha-carrying inputs (text layers, qtrle/vp9-alpha) can also
            // take the fast path: instead of replacing alpha outright the
            // coverage multiplies against the input's own alpha through
            // extractplanes+blend+alphamerge — still 6.7x faster than geq
            let static_mask_fastpath = clip.mask.is_some()
                && !mask_animated
                && clip_clean;
            if !static_mask_fastpath && let Some(mask) = mask_filter(clip, false, clip.timeline_start) {
                effect_prefix.push(mask);
            }
            effect_prefix.extend(effect_filters(
                clip,
                clip.timeline_start,
                project.frame_rate,
            ));
            if clip.transform.flip_horizontal {
                effect_prefix.push("hflip".into());
            }
            if clip.transform.flip_vertical {
                effect_prefix.push("vflip".into());
            }
            let crop_prefix = if effect_prefix.is_empty() {
                String::new()
            } else {
                format!("{},", effect_prefix.join(","))
            };
            let rotation_anchor_pad = rotation_anchor_prefilter(clip)
                .map(|filter| format!("{filter},"))
                .unwrap_or_default();
            let position_anchor_x = if rotation_anchor_pad.is_empty() {
                clip.transform.anchor_x
            } else {
                0.5
            };
            let position_anchor_y = if rotation_anchor_pad.is_empty() {
                clip.transform.anchor_y
            } else {
                0.5
            };
            if static_mask_fastpath {
                // alphamerge the looped single-evaluation coverage mask ahead
                // of the animated scale: coverage is resolution-independent
                // (normalized X/W,Y/H) so applying it at the constant input
                // size matches the geq form exactly, at memcpy cost per frame
                let probe = crate::media::probe_media_lenient(&clip.asset.path).ok();
                let (mw, mh) = probe
                    .as_ref()
                    .and_then(|info| info.width.zip(info.height))
                    .unwrap_or((project.canvas.width, project.canvas.height));
                let coverage = mask_coverage_expression(clip, clip.timeline_start, "T")
                    .unwrap_or_else(|| "1".to_string());
                parts.push(format!(
                    "color=c=black:size={}x{}:rate={},format=gray,geq=lum='255*min(max({},0),1)',select='eq(n,0)',loop=loop=-1:size=1,fps={}[masksrc{}]",
                    mw,
                    mh,
                    format_number(project.frame_rate),
                    coverage,
                    format_number(project.frame_rate),
                    index,
                ));
                // crop is excluded by the fast-path condition, so the only
                // possible pre-mask item is the size-preserving color
                // normalization — everything else (effects, flips) goes
                // after the merge, exactly where the original chain had
                // them relative to the mask
                let pre_merge = input_color_normalize_filter(clip, config)
                    .map(|filter| format!("{filter},"))
                    .unwrap_or_default();
                let mut post_merge = effect_filters(
                    clip,
                    clip.timeline_start,
                    project.frame_rate,
                );
                if clip.transform.flip_horizontal {
                    post_merge.push("hflip".into());
                }
                if clip.transform.flip_vertical {
                    post_merge.push("vflip".into());
                }
                let post_merge_segment = if post_merge.is_empty() {
                    String::new()
                } else {
                    format!(",{}", post_merge.join(","))
                };
                if codec_opaque {
                    parts.push(format!(
                        "[{input_index}:v]fps={},setpts=PTS+{}/TB,{}format=rgba[ovpre{}];[ovpre{}][masksrc{}]alphamerge{}[ovm{}]",
                        format_number(project.frame_rate),
                        format_number(start),
                        pre_merge,
                        index,
                        index,
                        index,
                        post_merge_segment,
                        index,
                    ));
                } else {
                    // alpha-carrying input: extract the existing alpha,
                    // multiply by coverage, merge back — the mask dims the
                    // input's own transparency instead of replacing it
                    parts.push(format!(
                        "[{input_index}:v]fps={},setpts=PTS+{}/TB,{}format=rgba,split=2[ovprem{}][ovprea{}];[ovprea{}]extractplanes=a[ovsrca{}];[ovsrca{}][masksrc{}]blend=all_mode=multiply[ovma{}];[ovprem{}][ovma{}]alphamerge{}[ovm{}]",
                        format_number(project.frame_rate),
                        format_number(start),
                        pre_merge,
                        index,
                        index,
                        index,
                        index,
                        index,
                        index,
                        index,
                        index,
                        index,
                        post_merge_segment,
                        index,
                    ));
                }
                parts.push(format!(
                    "[ovm{}]scale=w='trunc(iw*({})/2)*2':h='trunc(ih*({})/2)*2':eval=frame,format=rgba,{}rotate='{}':c=none,format=rgba,geq=r='r(X,Y)':a='alpha(X,Y)*({})'[{}]",
                    index,
                    scale_x_expression,
                    scale_y_expression,
                    rotation_anchor_pad,
                    rotation_expression,
                    opacity_expression,
                    overlay_label
                ));
            } else {
            parts.push(format!(
            "[{input_index}:v]{}fps={},setpts=PTS+{}/TB,scale=w='trunc(iw*({})/2)*2':h='trunc(ih*({})/2)*2':eval=frame,format=rgba,{}rotate='{}':c=none,format=rgba,geq=r='r(X,Y)':a='alpha(X,Y)*({})'[{}]",
            crop_prefix,
            format_number(project.frame_rate),
            format_number(start),
            scale_x_expression,
            scale_y_expression,
            rotation_anchor_pad,
            rotation_expression,
            opacity_expression,
            overlay_label
        ));
            }
            let x_expression = format!(
                "{}+(0.5-{})*w",
                keyframed_time_expression(clip, "transform.x", clip.transform.x, start),
                format_number(position_anchor_x)
            );
            let y_expression = format!(
                "{}+(0.5-{})*h",
                keyframed_time_expression(clip, "transform.y", clip.transform.y, start),
                format_number(position_anchor_y)
            );
            let drop_shadow = clip.effects.iter().find(|effect| {
                effect.enabled && matches!(effect.kind, crate::model::EffectKind::DropShadow)
            });
            if clip.blend_mode == BlendMode::Normal {
                let base_input = if let Some(shadow) = drop_shadow {
                    let dx = number_param(&shadow.params, "x", 6.0).clamp(-512.0, 512.0);
                    let dy = number_param(&shadow.params, "y", 6.0).clamp(-512.0, 512.0);
                    let softness = number_param(&shadow.params, "softness", 6.0).clamp(0.0, 128.0);
                    let shadow_opacity = number_param(&shadow.params, "opacity", 0.6).clamp(0.0, 1.0);
                    let shadow_src = format!("{}shsrc", overlay_label);
                    let shadow_main = format!("{}main", overlay_label);
                    let shadow_dark = format!("{}dark", overlay_label);
                    let shadowed = format!("{}shbase", overlay_label);
                    parts.push(format!(
                        "[{}]split=2[{}][{}]",
                        overlay_label, shadow_main, shadow_src
                    ));
                    parts.push(format!(
                        "[{}]colorchannelmixer=rr=0:gg=0:bb=0,gblur=sigma={},colorchannelmixer=aa={}[{}]",
                        shadow_src,
                        format_number(softness.max(0.4)),
                        format_number(shadow_opacity),
                        shadow_dark
                    ));
                    parts.push(format!(
                        "[{}][{}]overlay=x='(W-w)/2+{}+{}':y='(H-h)/2+{}+{}':enable='between(t,{},{})'[{}]",
                        current,
                        shadow_dark,
                        x_expression,
                        format_number(dx),
                        y_expression,
                        format_number(dy),
                        format_number(start),
                        format_number(end),
                        shadowed
                    ));
                    shadowed
                } else {
                    current.clone()
                };
                let overlay_input = if drop_shadow.is_some() {
                    format!("{}main", overlay_label)
                } else {
                    overlay_label.clone()
                };
                parts.push(format!(
                    "[{}][{}]overlay=x='(W-w)/2+{}':y='(H-h)/2+{}':enable='between(t,{},{})'[{}]",
                    base_input,
                    overlay_input,
                    x_expression,
                    y_expression,
                    format_number(start),
                    format_number(end),
                    output_label
                ));
            } else {
                let blend_base = format!("bb{index}");
                let canvas_base = format!("bc{index}");
                let final_base = format!("bf{index}");
                let canvas = format!("canvas{index}");
                let positioned = format!("pos{index}");
                let blended = format!("blend{index}");
                parts.push(format!(
                    "[{}]split=3[{}][{}][{}]",
                    current, blend_base, canvas_base, final_base
                ));
                parts.push(format!(
                    "[{}]format=rgba,colorchannelmixer=aa=0[{}]",
                    canvas_base, canvas
                ));
                let positioned_split_a = format!("posblendin{index}");
                let positioned_split_b = format!("posalphain{index}");
                parts.push(format!(
                    "[{}][{}]overlay=x='(W-w)/2+{}':y='(H-h)/2+{}':enable='between(t,{},{})'[{}]",
                    canvas,
                    overlay_label,
                    x_expression,
                    y_expression,
                    format_number(start),
                    format_number(end),
                    positioned
                ));
                parts.push(format!("[{}]format=rgba[{}fmt]", positioned, positioned));
                parts.push(format!(
                    "[{}fmt]split=2[{}][{}]",
                    positioned, positioned_split_a, positioned_split_b
                ));
                let alpha = format!("posalpha{index}");
                let blend_rgb = format!("blendrgb{index}");
                let masked = format!("masked{index}");
                parts.push(format!(
                    "[{}]colorchannelmixer=aa=1[{}opq]",
                    positioned_split_a, positioned_split_a
                ));
                parts.push(format!(
                    "[{}]format=rgba[{}bf]", blend_base, blend_base
                ));
                parts.push(format!(
                    "[{}bf][{}opq]blend=all_mode={}:all_opacity=1[{}]",
                    blend_base,
                    positioned_split_a,
                    ffmpeg_blend_mode(clip.blend_mode),
                    blended
                ));
                parts.push(format!(
                    "[{}]extractplanes=a[{}]",
                    positioned_split_b, alpha
                ));
                parts.push(format!("[{}]format=rgb24[{}]", blended, blend_rgb));
                parts.push(format!("[{}][{}]alphamerge[{}]", blend_rgb, alpha, masked));
                parts.push(format!(
                    "[{}][{}]overlay=0:0[{}]",
                    final_base, masked, output_label
                ));
            }
            current = output_label;
        }
    }
    current
}

fn apply_composite_pass(
    project: &Project,
    base_input: &Path,
    output: &Path,
    visual_layers: &[VisualLayer<'_>],
    audio_clips: &[(Clip, f64)],
    config: &ExportConfig,
    cancelled: Option<Arc<AtomicBool>>,
) -> Result<(), ExportError> {
    let mut args = vec![
        "-hide_banner".into(),
        "-y".into(),
        "-i".into(),
        base_input.to_string_lossy().into_owned(),
    ];
    let overlay_clips: Vec<&Clip> = visual_layers
        .iter()
        .filter(|layer| {
            layer.kind == VisualLayerKind::Media
                || (layer.kind == VisualLayerKind::Text && text_layer_needs_input(layer.clip))
        })
        .map(|layer| layer.clip)
        .collect();
    for layer in visual_layers.iter().filter(|layer| {
        layer.kind == VisualLayerKind::Media
            || (layer.kind == VisualLayerKind::Text && text_layer_needs_input(layer.clip))
    }) {
        let clip = layer.clip;
        if layer.kind == VisualLayerKind::Text {
            // rotated overlay text composites through the standard layer chain:
            // a transparent canvas-sized source the drawtext is rendered onto
            args.extend([
                "-f".into(),
                "lavfi".into(),
                "-i".into(),
                format!(
                    "color=c=black@0:size={}x{}:rate={},format=rgba",
                    project.canvas.width,
                    project.canvas.height,
                    format_number(project.frame_rate)
                ),
            ]);
            continue;
        }
        // Outgoing overlay clips keep compositing through the transition's
        // incoming handle, so the input must cover that extra tail.
        let tail_extension = match layer.transition_envelope {
            Some((_, window_end, true)) => {
                ((window_end - clip.end()).max(0.0)) * clip.speed.max(0.000_001)
            }
            _ => 0.0,
        };
        match clip.asset.media_type {
            crate::model::AssetType::Image => {
                args.extend([
                    "-loop".into(),
                    "1".into(),
                    "-t".into(),
                    format_time(clip.duration + tail_extension),
                    "-i".into(),
                    clip.asset.path.clone(),
                ]);
            }
            _ => {
                args.extend([
                    "-ss".into(),
                    format_time(clip.source_in),
                    "-t".into(),
                    format_time(clip.source_duration() + tail_extension),
                    "-i".into(),
                    clip.asset.path.clone(),
                ]);
            }
        }
    }

    let mut next_audio_input = 1 + overlay_clips.len();
    let mut audible_inputs = Vec::new();
    for (clip, ducking) in audio_clips {
        if !probe_has_audio(&clip.asset.path)? {
            continue;
        }
        args.extend([
            "-ss".into(),
            format_time(clip.source_in),
            "-t".into(),
            format_time(clip.source_duration()),
            "-i".into(),
            clip.asset.path.clone(),
        ]);
        audible_inputs.push((next_audio_input, clip, *ducking));
        next_audio_input += 1;
    }

    let mut parts = Vec::new();
    // Extend the base video with frozen frames when overlay or audio content
    // reaches past the end of the primary timeline. Without this the filter
    // graph terminates at the primary end and either truncates the export or
    // emits frozen frames without the overlay composition.
    let total_duration = project.duration();
    let primary_duration = project
        .primary_video_track()
        .map(|track| track.clips.iter().map(Clip::end).fold(0.0, f64::max))
        .unwrap_or(0.0);
    let pad_seconds = (total_duration - primary_duration).max(0.0);
    let current = if pad_seconds > 0.000_001 {
        let pad_frames = (pad_seconds * project.frame_rate).ceil().max(1.0) as u32 + 1;
        parts.push(format!(
            "[0:v]tpad=stop_mode=clone:stop={pad_frames},trim=end={},setpts=PTS-STARTPTS[basepad]",
            format_time(total_duration)
        ));
        "basepad".to_string()
    } else {
        "0:v".to_string()
    };
    let current =
        append_visual_composite_filters(project, &mut parts, current, visual_layers, 1, config);
    for (input_index, clip, _) in &audible_inputs {
        let label = format!("amixsrc{input_index}");
        let delay_ms = (clip.timeline_start * 1000.0).round().max(0.0) as u64;
        let mut chain = audio_filter_chain(clip);
        if !chain.is_empty() {
            chain.push(',');
        }
        parts.push(format!(
            "[{}:a]{}adelay={}:all=1[{}]",
            input_index, chain, delay_ms, label
        ));
    }
    let audio_map = if audible_inputs.is_empty() {
        "0:a?".to_string()
    } else {
        let mut normal_labels = vec!["[0:a]".to_string()];
        let mut ducking_labels = Vec::new();
        let mut ducking_amount = 0.0_f64;
        for (input_index, _, ducking) in &audible_inputs {
            let label = format!("[amixsrc{input_index}]");
            if *ducking > 0.000_001 {
                ducking_amount = ducking_amount.max(*ducking);
                ducking_labels.push(label);
            } else {
                normal_labels.push(label);
            }
        }
        let final_labels = if ducking_labels.is_empty() {
            normal_labels
        } else {
            let mut final_labels = Vec::new();
            let mut side_labels = Vec::new();
            for (index, label) in normal_labels.iter().enumerate() {
                let final_label = format!("nf{index}");
                let side_label = format!("ns{index}");
                parts.push(format!("{label}asplit=2[{final_label}][{side_label}]"));
                final_labels.push(format!("[{final_label}]"));
                side_labels.push(format!("[{side_label}]"));
            }
            parts.push(format!(
                "{}amix=inputs={}:duration=longest:dropout_transition=0[duckside]",
                side_labels.concat(),
                side_labels.len()
            ));
            parts.push(format!(
                "{}amix=inputs={}:duration=longest:dropout_transition=0[duckpre]",
                ducking_labels.concat(),
                ducking_labels.len()
            ));
            let ratio = 2.0 + ducking_amount * 18.0;
            let threshold = 0.08 - ducking_amount * 0.055;
            // normalize the sidechain key the same way render_audio_mix does:
            // compression depth collapses when mix scaling drops the key near
            // the threshold — hot limited key keeps ducking consistent
            parts.push(
                "[duckside]volume=8,alimiter=limit=0.9,aformat=sample_rates=48000:channel_layouts=stereo[duckkey];[duckpre]aformat=sample_rates=48000:channel_layouts=stereo[duckprest]"
                    .to_string(),
            );
            parts.push(format!(
                "[duckprest][duckkey]sidechaincompress=threshold={}:ratio={}:attack=20:release=450:makeup=1[duckedout]",
                format_number(threshold.max(0.005)),
                format_number(ratio)
            ));
            final_labels.push("[duckedout]".into());
            final_labels
        };
        let loudness = "";
        parts.push(format!(
            "{}amix=inputs={}:duration=longest:dropout_transition=0,{}alimiter=limit=0.95[aout]",
            final_labels.concat(),
            final_labels.len(),
            loudness
        ));
        "[aout]".to_string()
    };
    let filter_complex = if parts.is_empty() {
        format!("[0:v]{}[vfinal]", final_video_filter(config))
    } else {
        format!(
            "{};[{}]{}[vfinal]",
            parts.join(";"),
            current,
            final_video_filter(config)
        )
    };
    args.extend([
        "-filter_complex".into(),
        filter_complex,
        "-map".into(),
        "[vfinal]".into(),
        "-map".into(),
        audio_map,
        "-c:v".into(),
        config.video_codec.clone(),
        "-c:a".into(),
        config.audio_codec.clone(),
        "-movflags".into(),
        "+faststart".into(),
    ]);
    args.extend(video_quality_args(config));
    push_color_metadata(&mut args, config);
    // Guard against looped or over-long inputs extending the export past the
    // project end: the composite output is always clamped to the project
    // duration.
    args.extend(["-t".into(), format_time(total_duration)]);
    args.push(output.to_string_lossy().into_owned());
    run_ffmpeg_cancelled(&args, "video/text compositing", cancelled)
}

fn speed_ramp_track(clip: &Clip) -> Option<crate::model::KeyframeTrack> {
    clip.keyframes
        .iter()
        .find(|track| track.property == "speed" && track.points.len() > 1)
        .cloned()
}

fn stabilization_effect(clip: &Clip) -> Option<&crate::model::Effect> {
    clip.effects
        .iter()
        .find(|effect| effect.enabled && effect.kind == crate::model::EffectKind::Stabilize)
}

fn render_stabilized_intermediate(clip: &Clip, output: &Path) -> Result<Option<Clip>, ExportError> {
    let Some(effect) = stabilization_effect(clip) else {
        return Ok(None);
    };
    if clip.reverse || !matches!(clip.asset.media_type, crate::model::AssetType::Video) {
        return Ok(None);
    }
    let range = number_param(&effect.params, "range", 16.0).clamp(4.0, 64.0);
    let transforms = output.with_extension("trf");
    let _ = fs::remove_file(&transforms);
    let detect_filter = format!(
        "vidstabdetect=shakiness=5:accuracy=15:result={}",
        escape_filter_path(&transforms)
    );
    let detect_args = [
        "-hide_banner".into(),
        "-y".into(),
        "-ss".into(),
        format_time(clip.source_in),
        "-t".into(),
        format_time(clip.source_duration()),
        "-i".into(),
        clip.asset.path.clone(),
        "-vf".into(),
        detect_filter,
        "-an".into(),
        "-f".into(),
        "null".into(),
        "-".into(),
    ];
    run_ffmpeg(&detect_args, "stabilization analysis")?;

    let transform_filter = format!(
        "vidstabtransform=input={}:smoothing={}:zoom=1:optzoom=1:interpol=bilinear",
        escape_filter_path(&transforms),
        format_number(range)
    );
    let mut args = vec![
        "-hide_banner".into(),
        "-y".into(),
        "-ss".into(),
        format_time(clip.source_in),
        "-t".into(),
        format_time(clip.source_duration()),
        "-i".into(),
        clip.asset.path.clone(),
        "-vf".into(),
        transform_filter,
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        "0:a?".into(),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "veryfast".into(),
        "-crf".into(),
        "12".into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-c:a".into(),
        "aac".into(),
        "-b:a".into(),
        "192k".into(),
        output.to_string_lossy().into_owned(),
    ];
    if !output
        .extension()
        .is_some_and(|extension| extension == "mp4")
    {
        args.push("-f".into());
        args.push("mp4".into());
    }
    run_ffmpeg(&args, "stabilization render")?;
    let _ = fs::remove_file(&transforms);

    let mut stabilized = clip.clone();
    stabilized.asset.path = output.to_string_lossy().into_owned();
    stabilized.asset.proxy_path = None;
    stabilized.source_in = 0.0;
    for effect in &mut stabilized.effects {
        if effect.kind == crate::model::EffectKind::Stabilize {
            effect.enabled = false;
        }
    }
    Ok(Some(stabilized))
}

fn render_speed_ramp_intermediate(
    clip: &Clip,
    output: &Path,
    frame_rate: f64,
    pre_extension: f64,
    post_extension: f64,
) -> Result<Option<Clip>, ExportError> {
    if speed_ramp_track(clip).is_none() {
        return Ok(None);
    }
    if !matches!(clip.asset.media_type, crate::model::AssetType::Video) {
        return Ok(None);
    }
    if clip.reverse {
        let reversed_path = output.with_extension("reverse-source.mp4");
        let mut video_filter = "reverse".to_string();
        let mut audio_filter = "aresample=48000,areverse".to_string();
        if (clip.speed - 1.0).abs() > 0.000_001 {
            video_filter.push_str(&format!(",setpts=PTS/{}", format_number(clip.speed)));
            if clip.maintain_pitch {
                let mut remaining = clip.speed;
                let mut tempo = Vec::new();
                while remaining > 2.0 {
                    tempo.push("atempo=2.0".to_string());
                    remaining /= 2.0;
                }
                while remaining < 0.5 {
                    tempo.push("atempo=0.5".to_string());
                    remaining /= 0.5;
                }
                tempo.push(format!("atempo={}", format_number(remaining)));
                audio_filter.push(',');
                audio_filter.push_str(&tempo.join(","));
            } else {
                audio_filter.push_str(&format!(
                    ",rubberband=tempo={0}:pitch={0}",
                    format_number(clip.speed)
                ));
            }
        }
        video_filter.push_str(&format!(",fps={}", format_number(frame_rate)));
        let args = [
            "-hide_banner".into(),
            "-y".into(),
            "-ss".into(),
            format_time(clip.source_in),
            "-t".into(),
            format_time(clip.source_duration()),
            "-i".into(),
            clip.asset.path.clone(),
            "-vf".into(),
            video_filter,
            "-af".into(),
            audio_filter,
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-crf".into(),
            "16".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            "192k".into(),
            reversed_path.to_string_lossy().into_owned(),
        ];
        run_ffmpeg(&args, "reverse speed ramp preprocessing")?;
        let mut forward = clip.clone();
        forward.asset.path = reversed_path.to_string_lossy().into_owned();
        forward.asset.proxy_path = None;
        forward.reverse = false;
        forward.source_in = 0.0;
        forward.speed = 1.0;
        return render_speed_ramp_intermediate(
            &forward,
            output,
            frame_rate,
            pre_extension,
            post_extension,
        );
    }
    let duration = clip.duration.max(0.01);
    let pre_extension = pre_extension.max(0.0);
    let post_extension = post_extension.max(0.0);
    let extended_duration = (duration + pre_extension + post_extension).max(0.01);
    let frame_duration = 1.0 / frame_rate.max(1.0);
    // chunks shorter than one output frame cannot carry a frame each and
    // the concat silently drops them (measured: 16x0.033s chunks yield 3
    // frames instead of 16) — keep chunks at several frames minimum
    let chunk_duration = (extended_duration / 64.0).max(frame_duration * 4.0).min(0.25);
    let chunk_count = ((extended_duration / chunk_duration).ceil() as usize).clamp(1, 128);
    let has_audio = probe_has_audio(&clip.asset.path)?;
    // The ramp integral can consume more source than the media actually has
    // — most visibly for reverse ramps, where the reversed intermediate is
    // exactly the used window long: chunks then seek at or past EOF, decode
    // zero frames, and the concat deadlocks waiting for streams that never
    // produce anything. Clamp every read to the probed media end minus one
    // frame so each chunk yields at least one frame; the tpad clone below
    // extends that frame across the shortfall, which is the standard NLE
    // freeze-on-last-frame behavior for over-consumed sources.
    let media_end = crate::media::probe_media_lenient(&clip.asset.path)
        .ok()
        .map(|info| info.duration)
        .filter(|duration| duration.is_finite() && *duration > 0.0)
        .unwrap_or(f64::INFINITY)
        .min(clip.source_out());

    struct RampChunk {
        source_start: f64,
        read_window: f64,
        speed: f64,
        output_duration: f64,
    }
    let mut chunks = Vec::new();
    for index in 0..chunk_count {
        let output_start = -pre_extension + extended_duration * index as f64 / chunk_count as f64;
        let output_end =
            -pre_extension + extended_duration * (index + 1) as f64 / chunk_count as f64;
        let output_duration = (output_end - output_start).max(frame_duration * 0.5);
        let source_start =
            clip.source_in + crate::animation::speed_ramp_source_offset(clip, output_start);
        let source_end =
            clip.source_in + crate::animation::speed_ramp_source_offset(clip, output_end);
        let frame_margin = frame_duration + 0.002;
        let latest_start = (media_end - frame_margin).max(0.0);
        let source_start = source_start.max(0.0).min(latest_start);
        let source_end = source_end
            .max(source_start + 0.01)
            .min(media_end.max(source_start + 0.01));
        let source_duration = (source_end - source_start).max(0.01);
        let speed = (source_duration / output_duration).clamp(0.1, 10.0);
        // Slow-motion chunks consume very little source time, often less than
        // one input frame, which would produce empty chunk streams. Read a
        // padded window instead; the per-chunk normalization trims the excess.
        let read_window = (source_duration + 0.5).max(0.5);
        chunks.push(RampChunk {
            source_start,
            read_window,
            speed,
            output_duration,
        });
    }

    // ffmpeg crashes when a single filtergraph interleaves dozens of input
    // files, so long ramps are rendered in batches of at most 16 chunk inputs
    // and then stream-copy concatenated.
    let batch_size = 16usize;
    let batch_outputs: Vec<PathBuf> = if chunks.len() > batch_size {
        (0..chunks.len().div_ceil(batch_size))
            .map(|batch| output.with_extension(format!("rampbatch{batch}.mp4")))
            .collect()
    } else {
        vec![output.to_path_buf()]
    };

    for (batch_index, batch_output) in batch_outputs.iter().enumerate() {
        let batch_chunks =
            &chunks[batch_index * batch_size..((batch_index + 1) * batch_size).min(chunks.len())];
        let mut args = vec!["-hide_banner".into(), "-y".into()];
        for chunk in batch_chunks {
            args.extend([
                "-ss".into(),
                format_time(chunk.source_start),
                "-t".into(),
                format_time(chunk.read_window),
                "-i".into(),
                clip.asset.path.clone(),
            ]);
        }
        if !has_audio {
            args.extend([
                "-f".into(),
                "lavfi".into(),
                "-t".into(),
                format_time(extended_duration),
                "-i".into(),
                "anullsrc=channel_layout=stereo:sample_rate=48000".into(),
            ]);
        }

        let mut parts = Vec::new();
        let mut concat_inputs = Vec::new();
        for (index, chunk) in batch_chunks.iter().enumerate() {
            let video_label = format!("srv{index}");
            let audio_label = format!("sra{index}");
            // Normalize every ramp chunk to its exact output duration in both
            // streams. Source chunks can be shorter than one input frame and
            // atempo padding drifts audio lengths; without normalization the
            // concat desynchronizes and the ramp curve lands on wrong times.
            parts.push(format!(
                "[{index}:v]setpts=PTS-STARTPTS,setpts=PTS/{speed},fps={fps},tpad=stop_mode=clone:stop=2,trim=end={out},setpts=PTS-STARTPTS[{video_label}]",
                speed = format_number(chunk.speed),
                fps = format_number(frame_rate),
                out = format_time(chunk.output_duration)
            ));
            if has_audio {
                let tempo = if clip.maintain_pitch {
                    let mut remaining = chunk.speed;
                    let mut tempo = Vec::new();
                    while remaining > 2.0 {
                        tempo.push("atempo=2.0".to_string());
                        remaining /= 2.0;
                    }
                    while remaining < 0.5 {
                        tempo.push("atempo=0.5".to_string());
                        remaining /= 0.5;
                    }
                    tempo.push(format!("atempo={}", format_number(remaining)));
                    tempo.join(",")
                } else {
                    format!(
                        "rubberband=tempo={0}:pitch={0}",
                        format_number(chunk.speed)
                    )
                };
                parts.push(format!(
                    "[{index}:a]aresample=48000,{},apad,atrim=end={out}[{audio_label}]",
                    tempo,
                    out = format_time(chunk.output_duration)
                ));
            }
            concat_inputs.push(format!("[{video_label}]"));
            if has_audio {
                concat_inputs.push(format!("[{audio_label}]"));
            }
        }
        if has_audio {
            parts.push(format!(
                "{}concat=n={}:v=1:a=1[srvout][sraout]",
                concat_inputs.join(""),
                batch_chunks.len()
            ));
        } else {
            parts.push(format!(
                "{}concat=n={}:v=1:a=0[srvout]",
                concat_inputs.join(""),
                batch_chunks.len()
            ));
        }
        args.extend(["-filter_complex".into(), parts.join(";")]);
        args.extend(["-map".into(), "[srvout]".into()]);
        if has_audio {
            args.extend(["-map".into(), "[sraout]".into()]);
        } else {
            args.extend(["-map".into(), format!("{}:a", batch_chunks.len())]);
        }
        args.extend([
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-crf".into(),
            "16".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            "192k".into(),
            "-movflags".into(),
            "+faststart".into(),
            batch_output.to_string_lossy().into_owned(),
        ]);
        run_ffmpeg(&args, "speed ramp preprocessing")?;
    }

    if batch_outputs.len() > 1 {
        let concat_list = output.with_extension("rampconcat.txt");
        let listing = batch_outputs
            .iter()
            .map(|batch| format!("file '{}'", escape_concat_path(batch)))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(&concat_list, listing)?;
        let concat_args = [
            "-hide_banner".into(),
            "-y".into(),
            "-f".into(),
            "concat".into(),
            "-safe".into(),
            "0".into(),
            "-i".into(),
            concat_list.to_string_lossy().into_owned(),
            "-c".into(),
            "copy".into(),
            "-movflags".into(),
            "+faststart".into(),
            output.to_string_lossy().into_owned(),
        ];
        run_ffmpeg(&concat_args, "speed ramp batch concatenation")?;
        for batch in &batch_outputs {
            let _ = fs::remove_file(batch);
        }
        let _ = fs::remove_file(&concat_list);
    }

    let mut ramped = clip.clone();
    ramped.asset.path = output.to_string_lossy().into_owned();
    ramped.asset.proxy_path = None;
    ramped.source_in = pre_extension;
    ramped.speed = 1.0;
    ramped
        .keyframes
        .retain(|keyframe_track| keyframe_track.property != "speed");
    Ok(Some(ramped))
}

fn render_clip(
    project: &Project,
    clip: &Clip,
    output: &Path,
    config: &ExportConfig,
    pre_extension: f64,
    post_extension: f64,
) -> Result<(), ExportError> {
    let mut stabilized_clip = None;
    if pre_extension.abs() < 0.000_001 && post_extension.abs() < 0.000_001 {
        let stabilized_path = output.with_extension("stabilized.mp4");
        stabilized_clip = render_stabilized_intermediate(clip, &stabilized_path)?;
    }
    let ramped_clip = {
        let ramp_input = stabilized_clip.as_ref().unwrap_or(clip);
        let intermediate = output.with_extension("speedramp.mp4");
        render_speed_ramp_intermediate(
            ramp_input,
            &intermediate,
            project.frame_rate,
            pre_extension,
            post_extension,
        )?
    };
    let clip = ramped_clip
        .as_ref()
        .or(stabilized_clip.as_ref())
        .unwrap_or(clip);
    let desired_source_start = clip.source_in - pre_extension * clip.speed;
    let desired_source_end = clip.source_out() + post_extension * clip.speed;
    let media_duration = crate::media::probe_media(&clip.asset.path)
        .ok()
        .map(|info| info.duration);
    let actual_source_start = desired_source_start.max(0.0);
    let actual_source_end = if clip.loop_source {
        desired_source_end
    } else {
        media_duration
            .map(|duration| desired_source_end.min(duration))
            .unwrap_or(desired_source_end)
    };
    let source_duration = (actual_source_end - actual_source_start).max(0.001);
    let missing_pre_seconds = ((actual_source_start - desired_source_start) / clip.speed).max(0.0);
    let missing_post_seconds = ((desired_source_end - actual_source_end) / clip.speed).max(0.0);
    let is_text_clip = matches!(clip.asset.media_type, crate::model::AssetType::Text);
    let mut args = vec!["-hide_banner".into(), "-y".into()];
    if is_text_clip {
        args.push("-f".into());
        args.push("lavfi".into());
        args.push("-t".into());
        args.push(format_time(source_duration));
        args.push("-i".into());
        args.push(format!(
            "color=c={}:size={}x{}:rate={}",
            sanitize_color(&project.canvas.background, "black"),
            project.canvas.width,
            project.canvas.height,
            format_number(project.frame_rate)
        ));
    } else {
        let looped_concat_list = if clip.loop_source
            && !matches!(clip.asset.media_type, crate::model::AssetType::Image)
        {
            // Looping is assembled through the concat demuxer with per-entry
            // inpoint directives: every iteration replays exactly the used
            // source window with continuous timestamps. A plain -stream_loop
            // restarts timestamps and breaks downstream duration accounting.
            let iteration_length = media_duration
                .map(|duration| (duration - actual_source_start).max(0.01))
                .unwrap_or(source_duration);
            let iterations = (source_duration / iteration_length).ceil() as usize + 1;
            if iterations > 1 && media_duration.is_some() {
                let list_path = output.with_extension("looplist.txt");
                let entry = format!(
                    "file '{}'\ninpoint {}",
                    escape_concat_path(Path::new(&clip.asset.path)),
                    format_number(actual_source_start)
                );
                let listing = vec![entry; iterations.min(256)].join("\n");
                if fs::write(&list_path, listing).is_ok() {
                    Some(list_path)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(list_path) = &looped_concat_list {
            args.extend([
                "-f".into(),
                "concat".into(),
                "-safe".into(),
                "0".into(),
                "-i".into(),
                list_path.to_string_lossy().into_owned(),
            ]);
        } else {
            if matches!(clip.asset.media_type, crate::model::AssetType::Image) {
                args.push("-loop".into());
                args.push("1".into());
            } else {
                args.push("-ss".into());
                args.push(format_time(actual_source_start));
            }
            args.push("-t".into());
            args.push(format_time(source_duration));
            args.push("-i".into());
            args.push(clip.asset.path.clone());
        }
    }
    let has_audio = !is_text_clip && probe_has_audio(&clip.asset.path)?;
    if !has_audio {
        args.extend([
            "-f".into(),
            "lavfi".into(),
            "-t".into(),
            format_time(source_duration),
            "-i".into(),
            "anullsrc=channel_layout=stereo:sample_rate=48000".into(),
        ]);
    }

    let mut video_filter = padded_video_filter(
        project,
        clip,
        config,
        missing_pre_seconds,
        missing_post_seconds,
        pre_extension,
        post_extension,
    );
    if is_text_clip {
        let style = clip.text_style.clone().unwrap_or_default();
        let content = clip.text_content.as_deref().unwrap_or("");
        let font_file = style
            .font_file
            .as_deref()
            .unwrap_or("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf");
        // same drawtext feature set as overlay text layers — primary-track
        // titles otherwise silently lose shadow/background/alignment
        let shadow_color = sanitize_color(&style.shadow_color, "black@0.6");
        let background_color = sanitize_color(&style.background_color, "black@0");
        video_filter.push_str(&format!(
            ",drawtext=fontfile={}:text='{}':fontsize={}:fontcolor={}:borderw={}:bordercolor={}:shadowx={}:shadowy={}:shadowcolor={}:box={}:boxcolor={}:boxborderw={}:line_spacing={}:x={}+{}:y=(h-text_h)/2+{}",
            escape_drawtext(font_file),
            escape_drawtext(content),
            format_number(style.font_size.clamp(8.0, 400.0)),
            sanitize_color(&style.color, "white"),
            format_number(style.border_width),
            sanitize_color(&style.border_color, "black@0.75"),
            format_number(style.shadow_x),
            format_number(style.shadow_y),
            shadow_color,
            if style.box_padding > 0.0 { 1 } else { 0 },
            background_color,
            format_number(style.box_padding),
            format_number(style.line_spacing),
            text_align_x_base(style.align),
            // no transform.x/y here — inline primary clips get their
            // geometric transform applied by the segment transform chain,
            // adding the offsets in drawtext as well shifted them twice
            format_number(0.0),
            format_number(0.0)
        ));
    }
    let mut audio_filter = audio_filter_chain(clip);
    if missing_pre_seconds > 0.000_001 {
        if !audio_filter.is_empty() {
            audio_filter.push(',');
        }
        audio_filter.push_str(&format!(
            "adelay={}:all=1",
            (missing_pre_seconds * 1000.0).round() as u64
        ));
    }
    if missing_post_seconds > 0.000_001 {
        if !audio_filter.is_empty() {
            audio_filter.push(',');
        }
        audio_filter.push_str(&format!(
            "apad=pad_dur={}",
            format_number(missing_post_seconds)
        ));
    }
    // Trim the audio stream to the exact segment length at sample precision.
    // Lossy audio codecs encode in fixed-size frames, so without this the
    // container ends slightly after the video and the concat demuxer drifts
    // later segments later and later.
    if !audio_filter.is_empty() {
        audio_filter.push(',');
    }
    audio_filter.push_str("apad");
    audio_filter.push_str(&format!(
        ",atrim=end={}",
        format_time(
            ((clip.duration + pre_extension + post_extension) * project.frame_rate)
                .round()
                .max(1.0)
                / project.frame_rate
                + 0.5 / 48000.0
        )
    ));
    let mut video_map_label = String::new();
    let use_blur_fill = clip.fit_mode == crate::model::FitMode::BlurFill;
    let animated_transform = primary_transform_animation_needed(clip);
    if use_blur_fill || animated_transform {
        let mut graph = if use_blur_fill {
            blur_fill_video_graph(
                project,
                clip,
                config,
                missing_pre_seconds,
                missing_post_seconds,
                pre_extension,
                post_extension,
            )
        } else {
            format!("[0:v]{video_filter}[blurout]")
        };
        let output_label = if animated_transform {
            let transformed = primary_transform_graph(project, clip, "blurout", "ptout", pre_extension);
            graph.push(';');
            graph.push_str(&transformed);
            "[ptout]"
        } else {
            "[blurout]"
        };
        args.extend(["-filter_complex".into(), graph]);
        video_map_label = output_label.to_string();
    } else {
        args.extend(["-vf".into(), video_filter]);
    }
    // apply the audio chain to the synthesized silence track as well:
    // without it the raw anullsrc (length = source-consumption window) hits
    // the muxer unpadded, and -shortest truncates the retimed video to the
    // silence length — speed≠1 silent clips exported short
    args.extend(["-af".into(), audio_filter]);
    args.extend([
        "-map".into(),
        if use_blur_fill || animated_transform {
            video_map_label.clone()
        } else {
            "0:v:0".into()
        },
        "-map".into(),
        if has_audio {
            "0:a:0".into()
        } else {
            "1:a:0".into()
        },
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "veryfast".into(),
        "-crf".into(),
        "12".into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-c:a".into(),
        "pcm_s16le".into(),
        "-ar".into(),
        "48000".into(),
        "-ac".into(),
        "2".into(),
        "-t".into(),
        format_time(
            ((clip.duration + pre_extension + post_extension) * project.frame_rate)
                .round()
                .max(1.0)
                / project.frame_rate,
        ),
        "-shortest".into(),
        "-f".into(),
        "matroska".into(),
        output.to_string_lossy().into_owned(),
    ]);
    run_ffmpeg(&args, &format!("clip {}", clip.id))
}

fn render_gap(
    project: &Project,
    duration: f64,
    output: &Path,
    _config: &ExportConfig,
) -> Result<(), ExportError> {
    let video = format!(
        "color=c={}:s={}x{}:r={}:d={}",
        project.canvas.background,
        project.canvas.width,
        project.canvas.height,
        format_number(project.frame_rate),
        format_number(duration)
    );
    let audio = format!(
        "anullsrc=channel_layout=stereo:sample_rate=48000:d={}",
        format_number(duration)
    );
    run_ffmpeg(
        &[
            "-hide_banner".into(),
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            video,
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            audio,
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "1:a:0".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "veryfast".into(),
            "-crf".into(),
            "12".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-c:a".into(),
            "pcm_s16le".into(),
            "-ar".into(),
            "48000".into(),
            "-ac".into(),
            "2".into(),
            "-shortest".into(),
            "-f".into(),
            "matroska".into(),
            output.to_string_lossy().into_owned(),
        ],
        "timeline gap",
    )
}

fn keyframed_time_expression(clip: &Clip, property: &str, base: f64, clip_start: f64) -> String {
    keyframed_time_expression_with_var(clip, property, base, clip_start, "t")
}

fn keyframed_time_expression_with_var(
    clip: &Clip,
    property: &str,
    base: f64,
    clip_start: f64,
    time_var: &str,
) -> String {
    ffmpeg_keyframed_expression(clip, property, base, clip_start, time_var)
}

fn xfade_transition_name(transition: &Transition) -> &'static str {
    match transition.kind {
        TransitionKind::FadeBlack => "fadeblack",
        TransitionKind::FadeWhite => "fadewhite",
        TransitionKind::Dissolve => "dissolve",
        TransitionKind::WipeLeft => "wipeleft",
        TransitionKind::WipeRight => "wiperight",
        TransitionKind::WipeUp => "wipeup",
        TransitionKind::WipeDown => "wipedown",
        TransitionKind::SlideLeft => "slideleft",
        TransitionKind::SlideRight => "slideright",
        TransitionKind::SlideUp => "slideup",
        TransitionKind::SlideDown => "slidedown",
        TransitionKind::CircleOpen => "circleopen",
        TransitionKind::CircleClose => "circleclose",
        TransitionKind::CircleCrop => "circlecrop",
        TransitionKind::RectCrop => "rectcrop",
        TransitionKind::Distance => "distance",
        TransitionKind::Radial => "radial",
        TransitionKind::SmoothLeft => "smoothleft",
        TransitionKind::SmoothRight => "smoothright",
        TransitionKind::SmoothUp => "smoothup",
        TransitionKind::SmoothDown => "smoothdown",
        TransitionKind::VertOpen => "vertopen",
        TransitionKind::VertClose => "vertclose",
        TransitionKind::HorzOpen => "horzopen",
        TransitionKind::HorzClose => "horzclose",
        TransitionKind::Pixelize => "pixelize",
        TransitionKind::DiagTl => "diagtl",
        TransitionKind::DiagTr => "diagtr",
        TransitionKind::DiagBl => "diagbl",
        TransitionKind::DiagBr => "diagbr",
        TransitionKind::HlSlice => "hlslice",
        TransitionKind::HrSlice => "hrslice",
        TransitionKind::VuSlice => "vuslice",
        TransitionKind::VdSlice => "vdslice",
        TransitionKind::FadeGrays => "fadegrays",
        TransitionKind::WipeTl => "wipetl",
        TransitionKind::WipeTr => "wipetr",
        TransitionKind::WipeBl => "wipebl",
        TransitionKind::WipeBr => "wipebr",
        TransitionKind::SqueezeH => "squeezeh",
        TransitionKind::SqueezeV => "squeezev",
        TransitionKind::HBlur => "hblur",
    }
}

fn ffmpeg_blend_mode(mode: BlendMode) -> &'static str {
    match mode {
        BlendMode::Normal => "normal",
        BlendMode::Add => "addition",
        BlendMode::Multiply => "multiply",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::HardLight => "hardlight",
        BlendMode::SoftLight => "softlight",
        BlendMode::Burn => "burn",
        BlendMode::Dodge => "dodge",
        BlendMode::Subtract => "subtract",
    }
}

fn mask_filter(clip: &Clip, multiply_rgb: bool, time_origin: f64) -> Option<String> {
    mask_filter_with_var(clip, multiply_rgb, time_origin, "T")
}

fn mask_coverage_expression(clip: &Clip, time_origin: f64, time_var: &str) -> Option<String> {
    let mask = clip.mask.as_ref()?;
    let mask_x = keyframed_time_expression_with_var(clip, "mask.x", mask.x, time_origin, time_var);
    let mask_y = keyframed_time_expression_with_var(clip, "mask.y", mask.y, time_origin, time_var);
    let mask_width =
        keyframed_time_expression_with_var(clip, "mask.width", mask.width, time_origin, time_var);
    let mask_height =
        keyframed_time_expression_with_var(clip, "mask.height", mask.height, time_origin, time_var);
    let mask_feather =
        keyframed_time_expression_with_var(clip, "mask.feather", mask.feather, time_origin, time_var);
    let x0 = format!("({mask_x})*W");
    let y0 = format!("({mask_y})*H");
    let x1 = format!("({mask_x}+{mask_width})*W");
    let y1 = format!("({mask_y}+{mask_height})*H");
    let cx_norm = format!("({mask_x}+({mask_width})/2)");
    let cy_norm = format!("({mask_y}+({mask_height})/2)");
    let rotation_degrees = keyframed_time_expression_with_var(
        clip,
        "mask.rotation",
        mask.rotation_degrees,
        time_origin,
        time_var,
    );
    let radians = format!("(({rotation_degrees})*PI/180)");
    let cos = format!("cos({radians})");
    let sin = format!("sin({radians})");
    let xu = format!("({cx_norm}+((X/W-{cx_norm})*{cos}+(Y/H-{cy_norm})*{sin}))");
    let yv = format!("({cy_norm}+(-(X/W-{cx_norm})*{sin}+(Y/H-{cy_norm})*{cos}))");
    let coverage = match mask.kind {
        MaskKind::Rectangle => {
            let xp = format!("({xu})*W");
            let yp = format!("({yv})*H");
            if mask.feather <= 0.000_001 {
                format!("between({xp},{x0},{x1})*between({yp},{y0},{y1})")
            } else {
                let feather = format!("max({mask_feather},0.000001)*min(W,H)");
                let horizontal =
                    format!("min(({xp}-({x0}))/({feather}),(({x1})-{xp})/({feather}))");
                let vertical = format!("min(({yp}-({y0}))/({feather}),(({y1})-{yp})/({feather}))");
                format!("min(max(min({horizontal},{vertical}),0),1)")
            }
        }
        MaskKind::Linear => {
            let width = format!("max({mask_width},0.000001)");
            let progress = format!("(({xu})-({mask_x}))/{width}");
            if mask.feather <= 0.000_001 {
                format!("min(max({progress},0),1)")
            } else {
                let feather = format!("max({mask_feather},0.000001)");
                format!("min(max(({progress})/{feather},0),1)")
            }
        }
        MaskKind::Mirror => {
            let center = format!("({mask_x}+({mask_width})/2)");
            let half_width = format!("max(({mask_width})/2,0.000001)");
            let distance = format!("abs(({xu}-{center})/{half_width})");
            if mask.feather <= 0.000_001 {
                format!("min(max(1-({distance}),0),1)")
            } else {
                let feather = format!("max(({mask_feather})*2,0.000001)");
                format!("min(max((1-({distance}))/{feather},0),1)")
            }
        }
        MaskKind::Rounded => {
            let cx = format!("({mask_x}+({mask_width})/2)");
            let cy = format!("({mask_y}+({mask_height})/2)");
            let rx = format!("max(({mask_width})/2,0.000001)");
            let ry = format!("max(({mask_height})/2,0.000001)");
            let distance =
                format!("pow(pow(abs(({xu}-{cx})/{rx}),4)+pow(abs(({yv}-{cy})/{ry}),4),0.25)");
            if mask.feather <= 0.000_001 {
                format!("lte({distance},1)")
            } else {
                let feather = format!("max(({mask_feather})*2,0.000001)");
                format!("min(max((1-({distance}))/{feather},0),1)")
            }
        }
        MaskKind::Star => {
            let cx = format!("({mask_x}+({mask_width})/2)");
            let cy = format!("({mask_y}+({mask_height})/2)");
            let rx = format!("max(({mask_width})/2,0.000001)");
            let ry = format!("max(({mask_height})/2,0.000001)");
            let nx = format!("(({xu}-{cx})/{rx})");
            let ny = format!("(({yv}-{cy})/{ry})");
            let radius = format!("sqrt(pow({nx},2)+pow({ny},2))");
            let angle = format!("atan2({ny},{nx})");
            let boundary = format!("(0.78+0.22*cos(5*({angle})))");
            if mask.feather <= 0.000_001 {
                format!("lte({radius},{boundary})")
            } else {
                let feather = format!("max(({mask_feather})*2,0.000001)");
                format!("min(max((({boundary})-({radius}))/{feather},0),1)")
            }
        }
        MaskKind::Diamond => {
            let cx = format!("({mask_x}+({mask_width})/2)");
            let cy = format!("({mask_y}+({mask_height})/2)");
            let rx = format!("max(({mask_width})/2,0.000001)");
            let ry = format!("max(({mask_height})/2,0.000001)");
            let distance = format!("(abs(({xu}-{cx})/{rx})+abs(({yv}-{cy})/{ry}))");
            if mask.feather <= 0.000_001 {
                format!("lte({distance},1)")
            } else {
                let feather = format!("max(({mask_feather})*2,0.000001)");
                format!("min(max((1-({distance}))/{feather},0),1)")
            }
        }
        MaskKind::Heart => {
            // classic implicit heart curve (x^2+y^2-1)^3 - x^2*y^3 <= 0,
            // y flipped because screen space points down; scaled so the
            // shape fills the mask bounds
            let cx = format!("({mask_x}+({mask_width})/2)");
            let cy = format!("({mask_y}+({mask_height})/2)");
            let rx = format!("max(({mask_width})/2,0.000001)");
            let ry = format!("max(({mask_height})/2,0.000001)");
            let hx = format!("(({xu}-{cx})/{rx})*1.15");
            let hy = format!("(-({yv}-{cy})/{ry})*1.15+0.35");
            let value = format!(
                "(pow(pow({hx},2)+pow({hy},2)-1,3)-pow({hx},2)*pow({hy},3))"
            );
            if mask.feather <= 0.000_001 {
                format!("lte({value},0)")
            } else {
                let feather = format!("max(({mask_feather})*2.5,0.000001)");
                format!("min(max((0-({value}))/{feather},0),1)")
            }
        }
        MaskKind::Polygon => {
            let points = if mask.points.len() >= 3 {
                mask.points.clone()
            } else {
                vec![
                    [mask.x, mask.y],
                    [mask.x + mask.width, mask.y],
                    [mask.x + mask.width / 2.0, mask.y + mask.height],
                ]
            };
            let xu = "X/W";
            let yv = "Y/H";
            let crossings = points
                .iter()
                .enumerate()
                .map(|(index, a)| {
                    let b = points[(index + 1) % points.len()];
                    let point_expression = |point_index: usize, axis: usize, base: f64| {
                        let axis_name = if axis == 0 { "x" } else { "y" };
                        keyframed_time_expression_with_var(
                            clip,
                            &format!("mask.point.{point_index}.{axis_name}"),
                            base,
                            time_origin,
                            time_var,
                        )
                    };
                    let next_index = (index + 1) % points.len();
                    let ax = point_expression(index, 0, a[0]);
                    let ay = point_expression(index, 1, a[1]);
                    let bx = point_expression(next_index, 0, b[0]);
                    let by = point_expression(next_index, 1, b[1]);
                    format!(
                        "abs(gt({ay},{yv})-gt({by},{yv}))*lt({xu},(({bx})-({ax}))*({yv}-({ay}))/(({by})-({ay}))+({ax}))"
                    )
                })
                .collect::<Vec<_>>()
                .join("+");
            format!("mod({crossings},2)")
        }
        MaskKind::Ellipse => {
            let cx = format!("({mask_x}+({mask_width})/2)");
            let cy = format!("({mask_y}+({mask_height})/2)");
            let rx = format!("max(({mask_width})/2,0.000001)");
            let ry = format!("max(({mask_height})/2,0.000001)");
            let distance = format!("sqrt(pow(({xu}-{cx})/{rx},2)+pow(({yv}-{cy})/{ry},2))");
            if mask.feather <= 0.000_001 {
                format!("lte({distance},1)")
            } else {
                let feather = format!("max(({mask_feather})*2,0.000001)");
                format!("min(max((1-({distance}))/{feather},0),1)")
            }
        }
    };
    let coverage = if mask.invert {
        format!("1-({coverage})")
    } else {
        coverage
    };
    Some(coverage)
}

fn mask_filter_with_var(
    clip: &Clip,
    multiply_rgb: bool,
    time_origin: f64,
    time_var: &str,
) -> Option<String> {
    let coverage = mask_coverage_expression(clip, time_origin, time_var)?;
    let rgb = if multiply_rgb {
        format!("r='r(X,Y)*({coverage})':g='g(X,Y)*({coverage})':b='b(X,Y)*({coverage})'")
    } else {
        // unspecified planes pass through unchanged — skipping the explicit
        // g/b passthrough expressions halves the per-pixel geq cost with
        // byte-identical output (verified against the four-plane form)
        "r='r(X,Y)'".to_string()
    };
    Some(format!("format=rgba,geq={rgb}:a='alpha(X,Y)*({coverage})'"))
}

pub fn clip_visual_prefilters(clip: &Clip, time_origin: f64, frame_rate: f64) -> Vec<String> {
    let mut filters = Vec::new();
    if let Some(crop) = animated_crop_filter(clip, frame_rate) {
        filters.push(crop);
    }
    if let Some(mask) = mask_filter(clip, false, time_origin) {
        filters.push(mask);
    }
    filters.extend(effect_filters(clip, time_origin, frame_rate));
    if clip.transform.flip_horizontal {
        filters.push("hflip".into());
    }
    if clip.transform.flip_vertical {
        filters.push("vflip".into());
    }
    filters
}

fn animated_crop_filter(clip: &Clip, frame_rate: f64) -> Option<String> {
    animated_crop_filter_at(clip, frame_rate, clip.timeline_start)
}

fn animated_crop_filter_at(clip: &Clip, _frame_rate: f64, clip_start: f64) -> Option<String> {
    // per-frame expression crop: ffmpeg evaluates crop width/height/x/y every
    // frame, so keyframed crop edges animate exactly like keyframed opacity
    // does — the previous sendcmd approach missed because its command times
    // are clip-local while the streams run on timeline time
    let animated = ["left", "right", "top", "bottom"].iter().any(|parameter| {
        let property = format!("crop.{parameter}");
        clip.keyframes
            .iter()
            .any(|track| track.property == property && track.points.len() > 1)
    });
    if !animated {
        return crop_filter(clip);
    }
    let edge = |parameter: &str| -> String {
        let property = format!("crop.{parameter}");
        let base = match parameter {
            "left" => clip.crop.left,
            "right" => clip.crop.right,
            "top" => clip.crop.top,
            _ => clip.crop.bottom,
        };
        let has_keys = clip
            .keyframes
            .iter()
            .any(|track| track.property == property && track.points.len() > 1);
        if has_keys {
            let raw = ffmpeg_keyframed_expression(clip, &property, base, clip_start, "t");
            // clamp each edge into [0, 0.95] so width/height never go negative
            format!("min(max(({}),0),0.95)", raw)
        } else {
            format_number(base.clamp(0.0, 0.95))
        }
    };
    let left = edge("left");
    let right = edge("right");
    let top = edge("top");
    let bottom = edge("bottom");
    Some(format!(
        "crop=w='iw*max(1-({})-({}),0.05)':h='ih*max(1-({})-({}),0.05)':x='iw*({})':y='ih*({})'",
        left, right, top, bottom, left, top
    ))
}

fn crop_filter(clip: &Clip) -> Option<String> {
    let crop = &clip.crop;
    let active = crop.left > 0.0 || crop.right > 0.0 || crop.top > 0.0 || crop.bottom > 0.0;
    active.then(|| {
        format!(
            "crop=iw-iw*{}-iw*{}:ih-ih*{}-ih*{}:iw*{}:ih*{}",
            format_number(crop.left),
            format_number(crop.right),
            format_number(crop.top),
            format_number(crop.bottom),
            format_number(crop.left),
            format_number(crop.top)
        )
    })
}

fn effect_instance_name(effect: &crate::model::Effect) -> String {
    format!(
        "fx{:x}",
        stable_hash_bytes(effect.id.as_bytes(), 0xfeed_u64)
    )
}

#[allow(clippy::too_many_arguments)]
fn keyframed_sendcmd_prefix(
    clip: &Clip,
    effect: &crate::model::Effect,
    effect_name: &str,
    parameter: &str,
    command_parameter: &str,
    default: f64,
    filter_name: &str,
    frame_rate: f64,
    minimum: f64,
    maximum: f64,
) -> Option<(String, String)> {
    let property = format!("effect.{effect_name}.{parameter}");
    let track = clip
        .keyframes
        .iter()
        .find(|track| track.property == property && track.points.len() > 1)?;
    let instance = effect_instance_name(effect);
    let target = format!("{filter_name}@{instance}");
    let duration = clip.duration.max(0.001);
    let step = (1.0 / frame_rate.clamp(1.0, 120.0)).max(duration / 240.0);
    let steps = (duration / step).ceil().max(1.0) as usize;
    let mut commands = String::new();
    for index in 0..=steps {
        let start = index as f64 * step;
        let end = ((index + 1) as f64 * step).min(duration.max(step));
        let value = sample_keyframes(&track.points, start.min(duration))
            .unwrap_or_else(|| number_param(&effect.params, parameter, default))
            .clamp(minimum, maximum);
        commands.push_str(&format!(
            "{}-{} [enter] {target} {command_parameter} {};",
            format_number(start),
            format_number(end.max(start + 0.000_001)),
            format_number(value)
        ));
    }
    let initial = sample_keyframes(&track.points, 0.0)
        .unwrap_or_else(|| number_param(&effect.params, parameter, default))
        .clamp(minimum, maximum);
    Some((
        format!(
            "sendcmd='{commands}',{target}={command_parameter}={}",
            format_number(initial)
        ),
        instance,
    ))
}

#[allow(clippy::too_many_arguments)]
fn keyframed_sendcmd_multi_prefix(
    clip: &Clip,
    effect: &crate::model::Effect,
    effect_name: &str,
    specs: &[(String, String, f64, f64, f64, f64)],
    filter_name: &str,
    frame_rate: f64,
) -> Option<(String, String)> {
    let animated_specs: Vec<_> = specs
        .iter()
        .filter(|(parameter, _, _, _, _, _)| {
            let property = format!("effect.{effect_name}.{parameter}");
            clip.keyframes
                .iter()
                .any(|track| track.property == property && track.points.len() > 1)
        })
        .collect();
    if animated_specs.is_empty() {
        return None;
    }
    let instance = effect_instance_name(effect);
    let target = format!("{filter_name}@{instance}");
    let duration = clip.duration.max(0.001);
    let step = (1.0 / frame_rate.clamp(1.0, 120.0)).max(duration / 240.0);
    let steps = (duration / step).ceil().max(1.0) as usize;
    let mut commands = String::new();
    for index in 0..=steps {
        let start = index as f64 * step;
        let end = ((index + 1) as f64 * step).min(duration.max(step));
        let mut interval = Vec::new();
        for (parameter, command_parameter, default, minimum, maximum, scale) in &animated_specs {
            let property = format!("effect.{effect_name}.{parameter}");
            let Some(track) = clip
                .keyframes
                .iter()
                .find(|track| track.property == property)
            else {
                continue;
            };
            let value = sample_keyframes(&track.points, start.min(duration))
                .unwrap_or_else(|| number_param(&effect.params, parameter, *default))
                .clamp(*minimum, *maximum)
                * scale;
            interval.push(format!(
                "[enter] {target} {command_parameter} {}",
                format_number(value)
            ));
        }
        if !interval.is_empty() {
            commands.push_str(&format!(
                "{}-{} {};",
                format_number(start),
                format_number(end.max(start + 0.000_001)),
                interval.join(",")
            ));
        }
    }
    Some((format!("sendcmd='{commands}',"), instance))
}

fn keyframed_curves_filter(
    clip: &Clip,
    effect: &crate::model::Effect,
    frame_rate: f64,
) -> Option<String> {
    let parameters = ["shadows", "midtones", "highlights"];
    let tracks: Vec<_> = parameters
        .iter()
        .filter_map(|parameter| {
            let property = format!("effect.curves.{parameter}");
            clip.keyframes
                .iter()
                .find(|track| track.property == property && track.points.len() > 1)
                .map(|track| (parameter, track))
        })
        .collect();
    if tracks.is_empty() {
        return None;
    }
    let instance = effect_instance_name(effect);
    let target = format!("curves@{instance}");
    let duration = clip.duration.max(0.001);
    let step = (1.0 / frame_rate.clamp(1.0, 120.0)).max(duration / 240.0);
    let steps = (duration / step).ceil().max(1.0) as usize;
    let sample = |parameter: &str, time: f64| {
        let property = format!("effect.curves.{parameter}");
        clip.keyframes
            .iter()
            .find(|track| track.property == property)
            .and_then(|track| sample_keyframes(&track.points, time))
            .unwrap_or_else(|| number_param(&effect.params, parameter, 0.0))
            .clamp(-1.0, 1.0)
    };
    let points_at = |time: f64| {
        let shadows = sample("shadows", time);
        let midtones = sample("midtones", time);
        let highlights = sample("highlights", time);
        let shadow_y = (0.25 + shadows * 0.18).clamp(0.0, 1.0);
        let mid_y = (0.5 + midtones * 0.22).clamp(0.0, 1.0);
        let highlight_y = (0.75 + highlights * 0.18).clamp(0.0, 1.0);
        format!(
            "0/0_0.25/{}_0.5/{}_0.75/{}_1/1",
            format_number(shadow_y),
            format_number(mid_y),
            format_number(highlight_y)
        )
    };
    let mut commands = String::new();
    for index in 0..=steps {
        let start = index as f64 * step;
        let end = ((index + 1) as f64 * step).min(duration.max(step));
        commands.push_str(&format!(
            "{}-{} [enter] {target} m {};",
            format_number(start),
            format_number(end.max(start + 0.000_001)),
            points_at(start.min(duration))
        ));
    }
    let _ = tracks;
    Some(format!(
        "sendcmd='{commands}',{target}=m='{}'",
        points_at(0.0).replace('_', " ")
    ))
}

fn effect_amount_expression(
    clip: &Clip,
    effect: &crate::model::Effect,
    effect_name: &str,
    parameter: &str,
    default: f64,
    time_origin: f64,
) -> String {
    let base = number_param(
        &effect.params,
        parameter,
        number_param(&effect.params, "amount", default),
    );
    let specific_property = format!("effect.{effect_name}.{parameter}");
    let amount_property = format!("effect.{effect_name}.amount");
    let property = if clip
        .keyframes
        .iter()
        .any(|track| track.property == specific_property)
    {
        specific_property
    } else {
        amount_property
    };
    keyframed_time_expression_with_var(clip, &property, base, time_origin, "t")
}

fn eq_effect_filter(
    clip: &Clip,
    effect: &crate::model::Effect,
    effect_name: &str,
    parameter: &str,
    default: f64,
    time_origin: f64,
) -> String {
    let expression =
        effect_amount_expression(clip, effect, effect_name, parameter, default, time_origin);
    format!("eq={parameter}='{expression}':eval=frame")
}

fn selective_color_filter(effect: &crate::model::Effect) -> String {
    let range = effect
        .params
        .get("range")
        .and_then(|value| value.as_str())
        .unwrap_or("reds");
    let range = match range {
        "yellows" | "greens" | "cyans" | "blues" | "magentas" | "whites" | "neutrals"
        | "blacks" => range,
        _ => "reds",
    };
    let cyan = number_param(&effect.params, "cyan", 0.0).clamp(-1.0, 1.0);
    let magenta = number_param(&effect.params, "magenta", 0.0).clamp(-1.0, 1.0);
    let yellow = number_param(&effect.params, "yellow", 0.0).clamp(-1.0, 1.0);
    let black = number_param(&effect.params, "black", 0.0).clamp(-1.0, 1.0);
    let correction = format!(
        "{} {} {} {}",
        format_number(cyan),
        format_number(magenta),
        format_number(yellow),
        format_number(black)
    );
    format!("selectivecolor=correction_method=relative:{range}='{correction}'")
}

pub fn adjustment_effect_filters(clip: &Clip, time_origin: f64, frame_rate: f64) -> Vec<String> {
    let mut filters = Vec::new();
    for effect in clip.effects.iter().filter(|effect| effect.enabled) {
        match effect.kind {
            EffectKind::Brightness => {
                filters.push(eq_effect_filter(
                    clip,
                    effect,
                    "brightness",
                    "brightness",
                    0.0,
                    time_origin,
                ));
            }
            EffectKind::Contrast => {
                filters.push(eq_effect_filter(
                    clip,
                    effect,
                    "contrast",
                    "contrast",
                    1.0,
                    time_origin,
                ));
            }
            EffectKind::Saturation => {
                filters.push(eq_effect_filter(
                    clip,
                    effect,
                    "saturation",
                    "saturation",
                    1.0,
                    time_origin,
                ));
            }
            EffectKind::Gamma => {
                filters.push(eq_effect_filter(
                    clip,
                    effect,
                    "gamma",
                    "gamma",
                    1.0,
                    time_origin,
                ));
            }
            EffectKind::Temperature => {
                let mix = number_param(&effect.params, "mix", 1.0).clamp(0.0, 1.0);
                if let Some((filter, instance)) = keyframed_sendcmd_prefix(
                    clip,
                    effect,
                    "temperature",
                    "kelvin",
                    "temperature",
                    6500.0,
                    "colortemperature",
                    frame_rate,
                    1000.0,
                    40000.0,
                ) {
                    filters.push(format!("{filter}:mix={}", format_number(mix)));
                    let _ = instance;
                } else {
                    let kelvin =
                        number_param(&effect.params, "kelvin", 6500.0).clamp(1000.0, 40000.0);
                    filters.push(format!(
                        "colortemperature=temperature={}:mix={}",
                        format_number(kelvin),
                        format_number(mix)
                    ));
                }
            }
            EffectKind::Tint => {
                let color = effect
                    .params
                    .get("color")
                    .and_then(|value| value.as_str())
                    .unwrap_or("#ffffff");
                let (red, green, blue) = parse_hex_rgb(color).unwrap_or((1.0, 1.0, 1.0));
                filters.push(format!(
                    "colorchannelmixer=rr={}:gg={}:bb={}",
                    format_number(red),
                    format_number(green),
                    format_number(blue)
                ));
            }
            EffectKind::Curves => {
                if let Some(filter) = keyframed_curves_filter(clip, effect, frame_rate) {
                    filters.push(filter);
                } else {
                    let shadows = number_param(&effect.params, "shadows", -0.15).clamp(-1.0, 1.0);
                    let midtones = number_param(&effect.params, "midtones", 0.0).clamp(-1.0, 1.0);
                    let highlights =
                        number_param(&effect.params, "highlights", 0.15).clamp(-1.0, 1.0);
                    let shadow_y = (0.25 + shadows * 0.18).clamp(0.0, 1.0);
                    let mid_y = (0.5 + midtones * 0.22).clamp(0.0, 1.0);
                    let highlight_y = (0.75 + highlights * 0.18).clamp(0.0, 1.0);
                    filters.push(format!(
                        "curves=m='0/0 0.25/{} 0.5/{} 0.75/{} 1/1'",
                        format_number(shadow_y),
                        format_number(mid_y),
                        format_number(highlight_y)
                    ));
                }
            }
            EffectKind::ColorBalance => {
                let red = number_param(&effect.params, "red", 0.15).clamp(-1.0, 1.0);
                let green = number_param(&effect.params, "green", 0.0).clamp(-1.0, 1.0);
                let blue = number_param(&effect.params, "blue", 0.0).clamp(-1.0, 1.0);
                let tone = effect
                    .params
                    .get("tone")
                    .and_then(|value| value.as_str())
                    .unwrap_or("midtones");
                let (prefix, channel) = match tone {
                    "shadows" => ("s", "s"),
                    "highlights" => ("h", "h"),
                    _ => ("m", "m"),
                };
                let specs = vec![
                    ("red".into(), format!("r{prefix}"), 0.0, -1.0, 1.0, 1.0),
                    ("green".into(), format!("g{channel}"), 0.0, -1.0, 1.0, 1.0),
                    ("blue".into(), format!("b{channel}"), 0.0, -1.0, 1.0, 1.0),
                ];
                let (sendcmd, instance) = keyframed_sendcmd_multi_prefix(
                    clip,
                    effect,
                    "color_balance",
                    &specs,
                    "colorbalance",
                    frame_rate,
                )
                .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                .unwrap_or_default();
                filters.push(format!(
                    "{sendcmd}colorbalance{instance}=r{prefix}={}:g{channel}={}:b{channel}={}",
                    format_number(red),
                    format_number(green),
                    format_number(blue)
                ));
            }
            EffectKind::SelectiveColor => {
                filters.push(selective_color_filter(effect));
            }
            EffectKind::Blur => {
                if let Some((filter, _)) = keyframed_sendcmd_prefix(
                    clip, effect, "blur", "sigma", "sigma", 2.0, "gblur", frame_rate, 0.1, 100.0,
                ) {
                    filters.push(filter);
                } else {
                    let sigma = number_param(&effect.params, "sigma", 2.0).clamp(0.1, 100.0);
                    filters.push(format!("gblur=sigma={}", format_number(sigma)));
                }
            }
            EffectKind::Sharpen => {
                let amount = number_param(&effect.params, "amount", 1.0).clamp(0.0, 3.0);
                filters.push(format!("unsharp=5:5:{}:5:5:0", format_number(amount)));
            }
            EffectKind::Grayscale => filters.push("hue=s=0".into()),
            EffectKind::Sepia => filters.push(
                "colorchannelmixer=.393:.769:.189:0:.349:.686:.168:0:.272:.534:.131:0".into(),
            ),
            EffectKind::Invert => filters.push("negate".into()),
            EffectKind::HueRotate => {
                let expression = effect_amount_expression(
                    clip,
                    effect,
                    "hue_rotate",
                    "degrees",
                    90.0,
                    time_origin,
                );
                filters.push(format!("hue=h='{expression}'"));
            }
            EffectKind::Vignette => {
                let expression =
                    effect_amount_expression(clip, effect, "vignette", "angle", 0.7, time_origin);
                filters.push(format!("vignette=angle='{expression}':eval=frame"));
            }
            EffectKind::Noise => {
                let strength = number_param(&effect.params, "strength", 10.0).clamp(0.0, 100.0);
                filters.push(format!("noise=alls={}:allf=t+u", format_number(strength)));
            }
            EffectKind::VideoDenoise => {
                let strength = number_param(&effect.params, "strength", 4.0).clamp(0.0, 16.0);
                let specs = vec![
                    (
                        "strength".into(),
                        "luma_spatial".into(),
                        4.0,
                        0.0,
                        16.0,
                        1.0,
                    ),
                    (
                        "strength".into(),
                        "chroma_spatial".into(),
                        4.0,
                        0.0,
                        16.0,
                        0.75,
                    ),
                    ("strength".into(), "luma_tmp".into(), 4.0, 0.0, 24.0, 1.5),
                    ("strength".into(), "chroma_tmp".into(), 4.0, 0.0, 24.0, 1.5),
                ];
                let (sendcmd, instance) = keyframed_sendcmd_multi_prefix(
                    clip,
                    effect,
                    "video_denoise",
                    &specs,
                    "hqdn3d",
                    frame_rate,
                )
                .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                .unwrap_or_default();
                filters.push(format!(
                    "{sendcmd}hqdn3d{instance}={}:{}:{}:{}",
                    format_number(strength),
                    format_number(strength * 0.75),
                    format_number(strength * 1.5),
                    format_number(strength * 1.5)
                ));
            }
            EffectKind::Lut => {
                let path = effect
                    .params
                    .get("path")
                    .and_then(|value| value.as_str())
                    .unwrap_or("");
                if !path.trim().is_empty()
                    && path
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '/' | '.' | '_' | '-'))
                {
                    filters.push(format!("lut3d=file={}", path));
                }
            }
            _ => {
                // Adjustment layers accept the layer-agnostic visual effects
                // too — dropping them silently makes the layer look applied
                // in the inspector while the export ignores it. Per-clip
                // geometry/timing effects (stabilize, fades, chroma key,
                // corner pin, stroke...) stay meaningless on adjustments.
                use EffectKind::*;
                if matches!(
                    &effect.kind,
                    Amplify
                        | ChromaticAberration
                        | Deflicker
                        | Dehaze
                        | Deinterlace
                        | EdgeDetect
                        | Emboss
                        | Glitch
                        | LensDistortion
                        | Levels
                        | LiftGammaGain
                        | Mirror
                        | MotionBlur
                        | OldFilm
                        | Pixelate
                        | Posterize
                        | Scanlines
                        | SkinSmooth
                        | Vhs
                ) {
                    let mut proxy = clip.clone();
                    proxy.effects = vec![effect.clone()];
                    filters.extend(effect_filters(&proxy, time_origin, frame_rate));
                }
            }
        }
    }
    filters
}

fn corner_pin_filter(
    clip: &Clip,
    effect: &crate::model::Effect,
    time_origin: f64,
    frame_rate: f64,
) -> String {
    let defaults = [
        ("x0", 0.0),
        ("y0", 0.0),
        ("x1", 1.0),
        ("y1", 0.0),
        ("x2", 0.0),
        ("y2", 1.0),
        ("x3", 1.0),
        ("y3", 1.0),
    ];
    let mut perspective_values = HashMap::new();
    let mut geometry_values = HashMap::new();
    for (parameter, default) in defaults {
        let base = number_param(&effect.params, parameter, default);
        let property = format!("effect.corner_pin.{parameter}");
        perspective_values.insert(
            parameter,
            keyframed_time_expression_with_var(
                clip,
                &property,
                base,
                time_origin,
                &format!("((on-1)/{})", format_number(frame_rate)),
            ),
        );
        geometry_values.insert(
            parameter,
            keyframed_time_expression_with_var(clip, &property, base, time_origin, "T"),
        );
    }
    let value = |values: &HashMap<&str, String>, key: &str| {
        values.get(key).cloned().unwrap_or_else(|| "0".into())
    };
    let point = |values: &HashMap<&str, String>, x: &str, y: &str| {
        (
            format!("({})*W", value(values, x)),
            format!("({})*H", value(values, y)),
        )
    };
    let perspective = defaults
        .iter()
        .map(|(parameter, _)| {
            format!(
                "{parameter}='({})*{}'",
                value(&perspective_values, parameter),
                if parameter.starts_with('x') { "W" } else { "H" }
            )
        })
        .collect::<Vec<_>>()
        .join(":");
    let corners = [
        point(&geometry_values, "x0", "y0"),
        point(&geometry_values, "x1", "y1"),
        point(&geometry_values, "x3", "y3"),
        point(&geometry_values, "x2", "y2"),
    ];
    let crossings = corners
        .iter()
        .enumerate()
        .map(|(index, (ax, ay))| {
            let (bx, by) = &corners[(index + 1) % corners.len()];
            format!(
                "abs(gt({ay},Y)-gt({by},Y))*lt(X,(({bx})-({ax}))*(Y-({ay}))/(({by})-({ay}))+({ax}))"
            )
        })
        .collect::<Vec<_>>()
        .join("+");
    let coverage = format!("mod({crossings},2)");
    format!(
        "format=rgba,perspective={perspective}:sense=destination:interpolation=cubic:eval=frame,format=rgba,geq=r='r(X,Y)':a='alpha(X,Y)*({coverage})'"
    )
}

fn effect_filters(clip: &Clip, time_origin: f64, frame_rate: f64) -> Vec<String> {
    let mut filters = Vec::new();
    for effect in clip.effects.iter().filter(|effect| effect.enabled) {
        match effect.kind {
            EffectKind::Brightness => {
                filters.push(eq_effect_filter(
                    clip,
                    effect,
                    "brightness",
                    "brightness",
                    0.0,
                    time_origin,
                ));
            }
            EffectKind::Contrast => {
                filters.push(eq_effect_filter(
                    clip,
                    effect,
                    "contrast",
                    "contrast",
                    1.0,
                    time_origin,
                ));
            }
            EffectKind::Saturation => {
                filters.push(eq_effect_filter(
                    clip,
                    effect,
                    "saturation",
                    "saturation",
                    1.0,
                    time_origin,
                ));
            }
            EffectKind::Gamma => {
                filters.push(eq_effect_filter(
                    clip,
                    effect,
                    "gamma",
                    "gamma",
                    1.0,
                    time_origin,
                ));
            }
            EffectKind::Temperature => {
                let mix = number_param(&effect.params, "mix", 1.0).clamp(0.0, 1.0);
                if let Some((filter, instance)) = keyframed_sendcmd_prefix(
                    clip,
                    effect,
                    "temperature",
                    "kelvin",
                    "temperature",
                    6500.0,
                    "colortemperature",
                    frame_rate,
                    1000.0,
                    40000.0,
                ) {
                    filters.push(format!("{filter}:mix={}", format_number(mix)));
                    let _ = instance;
                } else {
                    let kelvin =
                        number_param(&effect.params, "kelvin", 6500.0).clamp(1000.0, 40000.0);
                    filters.push(format!(
                        "colortemperature=temperature={}:mix={}",
                        format_number(kelvin),
                        format_number(mix)
                    ));
                }
            }
            EffectKind::Tint => {
                let color = effect
                    .params
                    .get("color")
                    .and_then(|value| value.as_str())
                    .unwrap_or("#ffffff");
                let (red, green, blue) = parse_hex_rgb(color).unwrap_or((1.0, 1.0, 1.0));
                filters.push(format!(
                    "colorchannelmixer=rr={}:gg={}:bb={}",
                    format_number(red),
                    format_number(green),
                    format_number(blue)
                ));
            }
            EffectKind::Curves => {
                if let Some(filter) = keyframed_curves_filter(clip, effect, frame_rate) {
                    filters.push(filter);
                } else {
                    let shadows = number_param(&effect.params, "shadows", -0.15).clamp(-1.0, 1.0);
                    let midtones = number_param(&effect.params, "midtones", 0.0).clamp(-1.0, 1.0);
                    let highlights =
                        number_param(&effect.params, "highlights", 0.15).clamp(-1.0, 1.0);
                    let shadow_y = (0.25 + shadows * 0.18).clamp(0.0, 1.0);
                    let mid_y = (0.5 + midtones * 0.22).clamp(0.0, 1.0);
                    let highlight_y = (0.75 + highlights * 0.18).clamp(0.0, 1.0);
                    filters.push(format!(
                        "curves=m='0/0 0.25/{} 0.5/{} 0.75/{} 1/1'",
                        format_number(shadow_y),
                        format_number(mid_y),
                        format_number(highlight_y)
                    ));
                }
            }
            EffectKind::ColorBalance => {
                let red = number_param(&effect.params, "red", 0.15).clamp(-1.0, 1.0);
                let green = number_param(&effect.params, "green", 0.0).clamp(-1.0, 1.0);
                let blue = number_param(&effect.params, "blue", 0.0).clamp(-1.0, 1.0);
                let tone = effect
                    .params
                    .get("tone")
                    .and_then(|value| value.as_str())
                    .unwrap_or("midtones");
                let (prefix, channel) = match tone {
                    "shadows" => ("s", "s"),
                    "highlights" => ("h", "h"),
                    _ => ("m", "m"),
                };
                let specs = vec![
                    ("red".into(), format!("r{prefix}"), 0.0, -1.0, 1.0, 1.0),
                    ("green".into(), format!("g{channel}"), 0.0, -1.0, 1.0, 1.0),
                    ("blue".into(), format!("b{channel}"), 0.0, -1.0, 1.0, 1.0),
                ];
                let (sendcmd, instance) = keyframed_sendcmd_multi_prefix(
                    clip,
                    effect,
                    "color_balance",
                    &specs,
                    "colorbalance",
                    frame_rate,
                )
                .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                .unwrap_or_default();
                filters.push(format!(
                    "{sendcmd}colorbalance{instance}=r{prefix}={}:g{channel}={}:b{channel}={}",
                    format_number(red),
                    format_number(green),
                    format_number(blue)
                ));
            }
            EffectKind::SelectiveColor => {
                filters.push(selective_color_filter(effect));
            }
            EffectKind::ChromaticAberration => {
                let horizontal = number_param(&effect.params, "horizontal", 2.0).clamp(-64.0, 64.0);
                let vertical = number_param(&effect.params, "vertical", 0.0).clamp(-64.0, 64.0);
                let specs = vec![
                    ("horizontal".into(), "rh".into(), 2.0, -64.0, 64.0, 1.0),
                    ("horizontal".into(), "gh".into(), 2.0, -64.0, 64.0, -1.0),
                    ("vertical".into(), "rv".into(), 0.0, -64.0, 64.0, 1.0),
                    ("vertical".into(), "bv".into(), 0.0, -64.0, 64.0, -1.0),
                ];
                let (prefix, instance) = keyframed_sendcmd_multi_prefix(
                    clip,
                    effect,
                    "chromatic_aberration",
                    &specs,
                    "rgbashift",
                    frame_rate,
                )
                .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                .unwrap_or_default();
                filters.push(format!(
                    "{prefix}rgbashift{instance}=rh={}:rv={}:gh={}:gv={}:bh={}:bv={}:edge=wrap",
                    format_number(horizontal),
                    format_number(vertical),
                    format_number(-horizontal),
                    format_number(0.0),
                    format_number(0.0),
                    format_number(-vertical)
                ));
            }
            EffectKind::Mirror => {
                // the mirror effect reflects one half of the frame onto the
                // other about the center axis — a plain flip (sampling the
                // mirrored position wholesale) produces no symmetry at all
                let mode = effect
                    .params
                    .get("mode")
                    .and_then(|value| value.as_str())
                    .unwrap_or("horizontal");
                let (x, y) = if mode == "vertical" {
                    ("X", "lt(Y,H/2)*(H-1-Y)+gte(Y,H/2)*Y")
                } else {
                    ("lt(X,W/2)*X+gte(X,W/2)*(W-1-X)", "Y")
                };
                filters.push(format!("geq=r='r({x},{y})':g='g({x},{y})':b='b({x},{y})'"));
            }
            EffectKind::LensDistortion => {
                let k1 = number_param(&effect.params, "k1", 0.2).clamp(-1.0, 1.0);
                let k2 = number_param(&effect.params, "k2", 0.0).clamp(-1.0, 1.0);
                let specs = vec![
                    ("k1".into(), "k1".into(), 0.0, -1.0, 1.0, 1.0),
                    ("k2".into(), "k2".into(), 0.0, -1.0, 1.0, 1.0),
                ];
                let (sendcmd, instance) = keyframed_sendcmd_multi_prefix(
                    clip,
                    effect,
                    "lens_distortion",
                    &specs,
                    "lenscorrection",
                    frame_rate,
                )
                .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                .unwrap_or_default();
                filters.push(format!(
                    "{sendcmd}lenscorrection{instance}=k1={}:k2={}:i=bilinear",
                    format_number(k1),
                    format_number(k2)
                ));
            }
            EffectKind::SkinSmooth => {
                let radius = number_param(&effect.params, "radius", 1.6).clamp(0.1, 5.0);
                let strength = number_param(&effect.params, "strength", 0.65).clamp(-1.0, 1.0);
                let threshold = number_param(&effect.params, "threshold", 8.0).clamp(-30.0, 30.0);
                filters.push(format!(
                    "smartblur=lr={}:ls={}:lt={}",
                    format_number(radius),
                    format_number(strength),
                    format_number(threshold)
                ));
            }
            EffectKind::Amplify => {
                let radius = number_param(&effect.params, "radius", 2.0)
                    .clamp(1.0, 63.0)
                    .round();
                let factor = number_param(&effect.params, "factor", 2.0).clamp(0.0, 64.0);
                // amplify is temporal: it buffers `radius` frames before emitting,
                // so clone the tail frames to avoid starving the end of the clip.
                let tail_pad = format!("tpad=stop_mode=clone:stop={}", radius as u32 * 2 + 1);
                if let Some((filter, _)) = keyframed_sendcmd_prefix(
                    clip, effect, "amplify", "factor", "factor", 2.0, "amplify", frame_rate, 0.0,
                    64.0,
                ) {
                    filters.push(format!(
                        "{tail_pad},{filter}:radius={}",
                        format_number(radius)
                    ));
                } else {
                    filters.push(format!(
                        "{tail_pad},amplify=radius={}:factor={}",
                        format_number(radius),
                        format_number(factor)
                    ));
                }
            }
            EffectKind::CameraShake => {
                let amount = number_param(&effect.params, "amount", 0.5).clamp(0.0, 1.0);
                let amplitude = 2.0 + amount * 10.0;
                let margin = (amplitude + 2.0).ceil();
                filters.push(format!(
                    "crop=w='iw-{}':h='ih-{}':x='{}+sin(t*17)*{}':y='{}+cos(t*23)*{}'",
                    format_number(margin * 2.0),
                    format_number(margin * 2.0),
                    format_number(margin),
                    format_number(amplitude),
                    format_number(margin),
                    format_number(amplitude)
                ));
            }
            EffectKind::Emboss => {
                let amount = number_param(&effect.params, "amount", 1.0).clamp(0.0, 1.0);
                let strength = 1.0 + amount * 2.0;
                let matrix = format!("-{s} -1 0 -1 1 1 0 1 {s}", s = format_number(strength));
                filters.push(format!(
                    "convolution='{m}:{m}:{m}:{m}:1:1:1:1:128:128:128:0'",
                    m = matrix
                ));
            }
            EffectKind::Scanlines => {
                let amount = number_param(&effect.params, "amount", 0.4).clamp(0.0, 1.0);
                let depth = (1.0 - amount.clamp(0.0, 0.95)).max(0.05);
                filters.push(format!(
                    "geq=lum='lum(X,Y)*({}+{}*mod(Y,2))':cb='cb(X,Y)':cr='cr(X,Y)'",
                    format_number(depth),
                    format_number(1.0 - depth)
                ));
            }
            EffectKind::Glitch => {
                let amount = number_param(&effect.params, "amount", 0.5).clamp(0.0, 1.0);
                filters.push(format!(
                    "rgbashift=rh={}:rv=0:gh=0:gv={}:bh={}:bv=0,noise=alls={}:allf=t+u",
                    format_number(2.0 + amount * 10.0),
                    format_number(amount * 5.0),
                    format_number(-2.0 - amount * 10.0),
                    format_number(2.0 + amount * 14.0)
                ));
            }
            EffectKind::Vhs => {
                let amount = number_param(&effect.params, "amount", 0.6).clamp(0.0, 1.0);
                filters.push(format!(
                    "pad=iw+8:ih:4:0:color=black,crop=iw-8:ih:'4+{}*sin(2*PI*t*3)':0,noise=alls={}:allf=t,eq=saturation={}:contrast={},rgbashift=rh={}:bv={}",
                    format_number(1.0 + amount * 2.0),
                    format_number(2.0 + amount * 8.0),
                    format_number(0.9 - amount * 0.25),
                    format_number(1.0 + amount * 0.12),
                    format_number(1.0 + amount * 2.0),
                    format_number(-1.0 - amount * 2.0)
                ));
            }
            EffectKind::OldFilm => {
                let amount = number_param(&effect.params, "amount", 0.6).clamp(0.0, 1.0);
                filters.push(format!(
                    "noise=alls={}:allf=t,hue=s={}:h=8,eq=contrast={}:brightness={},vignette=PI/{}",
                    format_number(3.0 + amount * 10.0),
                    format_number((1.0 - amount * 0.75).max(0.0)),
                    format_number(1.0 + amount * 0.1),
                    format_number(-0.02 * amount),
                    format_number(4.0 - amount.min(0.8))
                ));
            }
            EffectKind::Levels => {
                let black_in = number_param(&effect.params, "black_in", 0.0).clamp(0.0, 1.0);
                let white_in = number_param(&effect.params, "white_in", 1.0).clamp(0.0, 1.0);
                let black_out = number_param(&effect.params, "black_out", 0.0).clamp(0.0, 1.0);
                let white_out = number_param(&effect.params, "white_out", 1.0).clamp(0.0, 1.0);
                let gamma = number_param(&effect.params, "gamma", 1.0).clamp(0.1, 10.0);
                filters.push(format!(
                    "colorlevels=rimin={}:gimin={}:bimin={}:rimax={}:gimax={}:bimax={}:romin={}:gomin={}:bomin={}:romax={}:gomax={}:bomax={}",
                    format_number(black_in), format_number(black_in), format_number(black_in),
                    format_number(white_in), format_number(white_in), format_number(white_in),
                    format_number(black_out), format_number(black_out), format_number(black_out),
                    format_number(white_out), format_number(white_out), format_number(white_out)
                ));
                if (gamma - 1.0).abs() > 0.001 {
                    // ffmpeg 4.4 has no standalone gamma filter; approximate
                    // the power curve through the master curves channel.
                    let midpoint = 0.5_f64.powf(1.0 / gamma);
                    filters.push(format!(
                        "curves=m='0/0 0.5/{} 1/1'",
                        format_number(midpoint)
                    ));
                }
            }
            EffectKind::LiftGammaGain => {
                // Per-channel lift/gamma/gain color wheels. Lift shifts the
                // black point, gain scales the white point, gamma bends the
                // midpoint; negative channel offsets tilt the curve toward
                // the complementary color like a color wheel would.
                let mut channels = Vec::new();
                let mut changed = false;
                for (channel, suffix) in [("r", "red"), ("g", "green"), ("b", "blue")] {
                    let lift = number_param(&effect.params, &format!("lift_{suffix}"), 0.0).clamp(-0.5, 0.5);
                    let gamma = number_param(&effect.params, &format!("gamma_{suffix}"), 1.0).clamp(0.2, 5.0);
                    let gain = number_param(&effect.params, &format!("gain_{suffix}"), 1.0).clamp(0.0, 3.0);
                    let black = lift.max(0.0);
                    let white = gain.clamp(0.05, 1.0);
                    let midpoint = (black + (white - black) * 0.5_f64.powf(gamma)).clamp(0.0, 1.0);
                    if lift.abs() > 0.001 || (gamma - 1.0).abs() > 0.001 || (gain - 1.0).abs() > 0.001 {
                        changed = true;
                    }
                    channels.push(format!(
                        "{channel}='0/{} 0.5/{} 1/{}'",
                        format_number(black),
                        format_number(midpoint),
                        format_number(white)
                    ));
                }
                if changed {
                    filters.push(format!("curves={}", channels.join(":")));
                }
            }
            EffectKind::Stroke => {
                // Border stroke around the frame content: four filled edge
                // boxes. Width in pixels, color as hex.
                let width = number_param(&effect.params, "width", 4.0).clamp(1.0, 128.0).round();
                let color = effect.params.get("color").and_then(|value| value.as_str()).unwrap_or("white").to_string();
                let color = sanitize_color(&color, "white");
                filters.push(format!(
                    "drawbox=x=0:y=0:w=iw:h={w}:c={c}:t=fill,drawbox=x=0:y=ih-{w}:w=iw:h={w}:c={c}:t=fill,drawbox=x=0:y=0:w={w}:h=ih:c={c}:t=fill,drawbox=x=iw-{w}:y=0:w={w}:h=ih:c={c}:t=fill",
                    w = format_number(width),
                    c = color
                ));
            }
            EffectKind::Lut => {
                // .cube LUT file — either an explicit user file or one of the
                // generated built-in looks. lut3d applies full strength.
                let file = effect
                    .params
                    .get("file")
                    .and_then(|value| value.as_str())
                    .or_else(|| effect.params.get("path").and_then(|value| value.as_str()))
                    .filter(|path| {
                        !path.trim().is_empty()
                            && path.chars().all(|ch| {
                                ch.is_ascii_alphanumeric() || matches!(ch, '/' | '.' | '_' | '-')
                            })
                    })
                    .map(std::path::PathBuf::from)
                    .filter(|path| path.exists());
                let builtin = effect
                    .params
                    .get("builtin")
                    .and_then(|value| value.as_str())
                    .and_then(|name| {
                        let dir = std::env::temp_dir().join("rustcut-luts");
                        let _ = std::fs::create_dir_all(&dir);
                        write_builtin_lut(&dir, name)
                    });
                if let Some(path) = file.or(builtin) {
                    filters.push(format!("lut3d=file='{}'", path.display()));
                }
            }
            EffectKind::Dehaze => {
                // Haze lifts blacks and compresses contrast with a cool
                // veil; dehazing deepens blacks, restores contrast and
                // saturation proportionally to strength.
                let strength = number_param(&effect.params, "strength", 0.5).clamp(0.0, 1.0);
                if strength > 0.001 {
                    let black_in = strength * 0.12;
                    let midpoint = 0.5 - strength * 0.05;
                    let saturation = 1.0 + strength * 0.5;
                    filters.push(format!(
                        "colorlevels=rimin={}:gimin={}:bimin={}",
                        format_number(black_in),
                        format_number(black_in),
                        format_number(black_in * 0.9)
                    ));
                    filters.push(format!(
                        "curves=m='0/0 0.5/{} 1/1'",
                        format_number(midpoint)
                    ));
                    filters.push(format!("eq=saturation={}", format_number(saturation)));
                }
            }
            EffectKind::CornerRadius => {
                // Rounded frame corners: alpha is zeroed outside the rounded
                // rectangle with a small smooth edge. Radius is a fraction of
                // the smaller frame dimension.
                let radius = number_param(&effect.params, "radius", 0.15).clamp(0.0, 0.5);
                if radius > 0.001 {
                    let rpx = format!("({})*min(W,H)", format_number(radius));
                    let cx = format!("if(lt(X,{r}),{r},if(gt(X,W-{r}),W-{r},X))", r = rpx);
                    let cy = format!("if(lt(Y,{r}),{r},if(gt(Y,H-{r}),H-{r},Y))", r = rpx);
                    filters.push(format!(
                        "format=rgba,geq=r='r(X,Y)':a='alpha(X,Y)*min(max(({r})-hypot(X-({cx}),Y-({cy}))+0.5,0),1)'",
                        r = rpx,
                        cx = cx,
                        cy = cy
                    ));
                }
            }
            EffectKind::Vibrance => {
                let intensity = number_param(&effect.params, "intensity", 0.3).clamp(-2.0, 2.0);
                filters.push(format!("vibrance=intensity={}", format_number(intensity)));
            }
            EffectKind::Deinterlace => {
                let mode = number_param(&effect.params, "mode", 0.0).round() as i64;
                filters.push(format!("yadif=mode={}", mode.clamp(0, 3)));
            }
            EffectKind::Deflicker => {
                let size = number_param(&effect.params, "size", 5.0)
                    .clamp(2.0, 129.0)
                    .round();
                filters.push(format!("deflicker=size={}:mode=0", format_number(size)));
            }
            EffectKind::EdgeDetect => {
                let low = number_param(&effect.params, "low", 0.1).clamp(0.0, 1.0);
                let high = number_param(&effect.params, "high", 0.4).clamp(0.0, 1.0);
                filters.push(format!(
                    "edgedetect=low={}:high={}",
                    format_number(low),
                    format_number(high.max(low + 0.01))
                ));
            }
            EffectKind::Posterize => {
                let colors = number_param(&effect.params, "colors", 8.0)
                    .clamp(2.0, 64.0)
                    .round();
                filters.push(format!("elbg=l={}:n=1", format_number(colors)));
            }
            EffectKind::CornerPin => {
                filters.push(corner_pin_filter(clip, effect, time_origin, frame_rate));
            }
            EffectKind::Blur => {
                if let Some((filter, _)) = keyframed_sendcmd_prefix(
                    clip, effect, "blur", "sigma", "sigma", 2.0, "gblur", frame_rate, 0.1, 100.0,
                ) {
                    filters.push(filter);
                } else {
                    let sigma = number_param(&effect.params, "sigma", 2.0).clamp(0.1, 100.0);
                    filters.push(format!("gblur=sigma={}", format_number(sigma)));
                }
            }
            EffectKind::Sharpen => {
                let amount = number_param(&effect.params, "amount", 1.0).clamp(0.0, 3.0);
                filters.push(format!("unsharp=5:5:{}:5:5:0", format_number(amount)));
            }
            EffectKind::Grayscale => {
                filters.push("hue=s=0".into());
            }
            EffectKind::Sepia => {
                filters.push(
                    "colorchannelmixer=.393:.769:.189:0:.349:.686:.168:0:.272:.534:.131:0".into(),
                );
            }
            EffectKind::Invert => {
                filters.push("negate".into());
            }
            EffectKind::HueRotate => {
                let expression = effect_amount_expression(
                    clip,
                    effect,
                    "hue_rotate",
                    "degrees",
                    90.0,
                    time_origin,
                );
                filters.push(format!("hue=h='{expression}'"));
            }
            EffectKind::Vignette => {
                let angle = number_param(&effect.params, "angle", 0.7).clamp(0.0, 1.57);
                filters.push(format!("vignette=angle={}", format_number(angle)));
            }
            EffectKind::Noise => {
                let strength = number_param(&effect.params, "strength", 10.0).clamp(0.0, 100.0);
                filters.push(format!("noise=alls={}:allf=t+u", format_number(strength)));
            }
            EffectKind::VideoDenoise => {
                let strength = number_param(&effect.params, "strength", 4.0).clamp(0.0, 16.0);
                let specs = vec![
                    (
                        "strength".into(),
                        "luma_spatial".into(),
                        4.0,
                        0.0,
                        16.0,
                        1.0,
                    ),
                    (
                        "strength".into(),
                        "chroma_spatial".into(),
                        4.0,
                        0.0,
                        16.0,
                        0.75,
                    ),
                    ("strength".into(), "luma_tmp".into(), 4.0, 0.0, 24.0, 1.5),
                    ("strength".into(), "chroma_tmp".into(), 4.0, 0.0, 24.0, 1.5),
                ];
                let (sendcmd, instance) = keyframed_sendcmd_multi_prefix(
                    clip,
                    effect,
                    "video_denoise",
                    &specs,
                    "hqdn3d",
                    frame_rate,
                )
                .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                .unwrap_or_default();
                filters.push(format!(
                    "{sendcmd}hqdn3d{instance}={}:{}:{}:{}",
                    format_number(strength),
                    format_number(strength * 0.75),
                    format_number(strength * 1.5),
                    format_number(strength * 1.5)
                ));
            }
            EffectKind::Pixelate => {
                let size =
                    effect_amount_expression(clip, effect, "pixelate", "size", 8.0, time_origin);
                // Round every step to even dimensions: the downscale/upscale
                // roundtrip otherwise produces odd or off-by-a-few-pixel
                // frames that break chroma-subsampled encoders downstream.
                filters.push(format!(
                    "scale=w='max(2,trunc(iw/({size})/2)*2)':h='max(2,trunc(ih/({size})/2)*2)':eval=frame,scale=w='max(2,trunc(iw*({size})/2)*2)':h='max(2,trunc(ih*({size})/2)*2)':flags=neighbor:eval=frame"
                ));
            }
            EffectKind::Stabilize => {
                let range = number_param(&effect.params, "range", 16.0).clamp(16.0, 64.0);
                let range = (range / 16.0).ceil() * 16.0;
                filters.push(format!(
                    "deshake=rx={}:ry={}",
                    format_number(range),
                    format_number(range)
                ));
            }
            EffectKind::MotionBlur => {
                let frames = number_param(&effect.params, "frames", 3.0)
                    .clamp(2.0, 16.0)
                    .round();
                filters.push(format!(
                    "tpad=stop_mode=clone:stop={},tmix=frames={}",
                    frames as u32,
                    format_number(frames)
                ));
            }
            EffectKind::MotionInterpolate => {
                filters.push(
                    "tpad=stop_mode=clone:stop=4,minterpolate=mi_mode=mci:mc_mode=aobmc:me_mode=bidir:vsbmc=1"
                        .into(),
                );
            }
            EffectKind::FadeIn => {
                let duration =
                    number_param(&effect.params, "duration", 0.5).clamp(0.01, clip.duration);
                // stream time zero is the start of the transition-handle
                // padding, not the content — a fade anchored at 0 is over
                // before the first real frame whenever the input is pre-padded
                filters.push(format!(
                    "fade=t=in:st={}:d={}",
                    format_number(time_origin),
                    format_number(duration)
                ));
            }
            EffectKind::ChromaKey => {
                let color = effect
                    .params
                    .get("color")
                    .and_then(|value| value.as_str())
                    .unwrap_or("green");
                let color = sanitize_color(color, "green");
                let similarity = number_param(&effect.params, "similarity", 0.3).clamp(0.01, 1.0);
                let blend = number_param(&effect.params, "blend", 0.1).clamp(0.0, 1.0);
                let spill = number_param(&effect.params, "spill", 0.5).clamp(0.0, 1.0);
                let specs = vec![
                    (
                        "similarity".into(),
                        "similarity".into(),
                        0.3,
                        0.01,
                        1.0,
                        0.01,
                    ),
                    ("blend".into(), "blend".into(), 0.1, 0.0, 1.0, 0.01),
                ];
                let (sendcmd, instance) = keyframed_sendcmd_multi_prefix(
                    clip,
                    effect,
                    "chroma_key",
                    &specs,
                    "chromakey",
                    frame_rate,
                )
                .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                .unwrap_or_default();
                filters.push(format!(
                    "{sendcmd}chromakey{instance}={}:{}:{}",
                    color,
                    format_number(similarity),
                    format_number(blend)
                ));
                if spill > 0.000_001 {
                    let screen_type = if color.contains("blue") {
                        "blue"
                    } else {
                        "green"
                    };
                    filters.push(format!(
                        "despill=type={}:mix={}:expand=0.15",
                        screen_type,
                        format_number(spill)
                    ));
                }
            }
            EffectKind::Custom(ref filter) => {
                let filter = filter.trim();
                if crate::model::valid_custom_filter(filter) {
                    filters.push(filter.to_string());
                }
            }
            EffectKind::FadeOut => {
                let duration =
                    number_param(&effect.params, "duration", 0.5).clamp(0.01, clip.duration);
                // same padding shift as fade-in: content ends at
                // time_origin + clip.duration in stream time — anchoring at
                // clip.duration alone fades the padding window and leaves the
                // content tail dead black (measured 0.3s early on showcase)
                let start = (time_origin + clip.duration - duration).max(0.0);
                filters.push(format!(
                    "fade=t=out:st={}:d={}",
                    format_number(start),
                    format_number(duration)
                ));
            }
            _ => {}
        }
    }
    filters
}

fn video_filter_chain(
    project: &Project,
    clip: &Clip,
    config: &ExportConfig,
    pre_extension: f64,
    post_extension: f64,
) -> String {
    video_filter_chain_impl(project, clip, config, pre_extension, post_extension, true)
}

/// Single-frame preview extraction feeds only a 0.2s window into the chain,
/// so the exact-length quantization below would have to clone dozens of
/// frames out of almost nothing — and ffmpeg 4.4's tpad clone mode segfaults
/// on such inputs. Preview chains skip quantization entirely; only the first
/// composited frame is consumed anyway.
fn video_filter_chain_preview(
    project: &Project,
    clip: &Clip,
    config: &ExportConfig,
) -> String {
    video_filter_chain_impl(project, clip, config, 0.0, 0.0, false)
}

fn video_filter_chain_impl(
    project: &Project,
    clip: &Clip,
    config: &ExportConfig,
    pre_extension: f64,
    post_extension: f64,
    quantize: bool,
) -> String {
    let mut filters = Vec::new();
    if let Some(color) = input_color_normalize_filter(clip, config) {
        filters.push(color);
    }
    if let Some(crop) = animated_crop_filter(clip, project.frame_rate) {
        filters.push(crop);
    }
    if let Some(mask) = mask_filter(clip, true, 0.0) {
        filters.push(mask);
    }
    match clip.fit_mode {
        crate::model::FitMode::Fit | crate::model::FitMode::BlurFill => {
            filters.extend([
                format!(
                    "scale={}x{}:force_original_aspect_ratio=decrease",
                    project.canvas.width, project.canvas.height
                ),
                format!(
                    "pad={}:{}:(ow-iw)/2:(oh-ih)/2:color={}",
                    project.canvas.width, project.canvas.height, project.canvas.background
                ),
            ]);
        }
        crate::model::FitMode::Fill => {
            filters.extend([
                format!(
                    "scale={}x{}:force_original_aspect_ratio=increase",
                    project.canvas.width, project.canvas.height
                ),
                format!(
                    "crop={}:{}:(iw-{})/2:(ih-{})/2",
                    project.canvas.width,
                    project.canvas.height,
                    project.canvas.width,
                    project.canvas.height
                ),
            ]);
        }
        crate::model::FitMode::Stretch => {
            filters.push(format!(
                "scale={}x{}",
                project.canvas.width, project.canvas.height
            ));
        }
    }
    if clip.transform.flip_horizontal {
        filters.push("hflip".into());
    }
    if clip.transform.flip_vertical {
        filters.push("vflip".into());
    }
    let optical_flow_retime =
        clip.optical_flow && clip.speed < 1.0 && (clip.speed - 1.0).abs() > 0.000_001;
    if (clip.speed - 1.0).abs() > 0.000_001 {
        if optical_flow_retime {
            filters.push("tpad=stop_mode=clone:stop=4".into());
            filters.push(format!(
                "minterpolate=fps={}:mi_mode=mci:mc_mode=aobmc:me_mode=bidir:vsbmc=1",
                format_number(project.frame_rate / clip.speed)
            ));
        }
        filters.push(format!("setpts=PTS/{}", format_number(clip.speed)));
    }
    filters.push(format!("fps={}", format_number(project.frame_rate)));
    // Normalize every segment to an exact frame count. Source frame rates
    // rarely match the project rate, so the fps filter alone leaves each
    // segment slightly long or short; those errors accumulate across concat.
    // Quantize to the project frame grid: chained xfade composition only
    // stays consistent when every segment length and every transition offset
    // is an integer number of frames.
    let exact_frames = ((clip.duration + pre_extension + post_extension) * project.frame_rate)
        .round()
        .max(1.0);
    let exact_duration = exact_frames / project.frame_rate;
    let pad_frames = exact_frames as u32 + 1;
    if quantize && pad_frames > 0 {
        filters.push(format!("tpad=stop_mode=clone:stop={pad_frames}"));
    }
    if quantize {
        filters.push(format!("trim=end={}", format_number(exact_duration)));
    }
    filters.push("setpts=PTS-STARTPTS".into());
    let has_effects = clip.effects.iter().any(|effect| effect.enabled);
    // the stream here still carries its transition-handle padding, so
    // content-local zero sits at pre_extension in stream time — fades and
    // effect keyframes must anchor there, not at zero (a zero anchor faded
    // the padding window and left the real tail dead black)
    filters.extend(effect_filters(clip, pre_extension, project.frame_rate));
    if has_effects {
        // Some effects (pixelate, lens distortion) resample the frame and can
        // drift the dimensions by a few pixels. Snap the frame back to the
        // exact canvas size so downstream concat/xfade inputs stay uniform.
        filters.push(format!(
            "scale={}x{}",
            project.canvas.width, project.canvas.height
        ));
    }
    filters.push(format!("format={}", config.pixel_format));
    filters.join(",")
}

fn audio_filter_chain(clip: &Clip) -> String {
    crate::audio::clip_audio_filter_chain(clip)
}

fn parse_hex_rgb(value: &str) -> Option<(f64, f64, f64)> {
    let value = value.strip_prefix('#')?;
    if value.len() != 6 {
        return None;
    }
    let red = u8::from_str_radix(&value[0..2], 16).ok()?;
    let green = u8::from_str_radix(&value[2..4], 16).ok()?;
    let blue = u8::from_str_radix(&value[4..6], 16).ok()?;
    Some((
        f64::from(red) / 255.0,
        f64::from(green) / 255.0,
        f64::from(blue) / 255.0,
    ))
}

fn sanitize_color(value: &str, fallback: &str) -> String {
    let valid = !value.is_empty()
        && value.len() <= 64
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '#' | '@' | '.' | 'x'));
    if valid {
        value.to_owned()
    } else {
        fallback.to_owned()
    }
}

pub(crate) fn text_align_x_base(align: crate::model::TextAlign) -> &'static str {
    match align {
        crate::model::TextAlign::Left => "0",
        crate::model::TextAlign::Center => "(w-text_w)/2",
        crate::model::TextAlign::Right => "w-text_w",
    }
}

fn escape_drawtext(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            ':' => out.push_str("\\:"),
            ',' => out.push_str("\\,"),
            '%' => out.push_str("\\%"),
            '[' => out.push_str("\\["),
            ']' => out.push_str("\\]"),
            // drawtext treats a literal newline as a line break; the
            // backslash-n escape renders as a single collapsed line instead
            '\n' => out.push('\n'),
            _ => out.push(ch),
        }
    }
    out
}

#[derive(Clone)]
struct InputColorMetadata {
    matrix: String,
    primaries: String,
    transfer: String,
    range: String,
}

type ColorMetadataCache = OnceLock<Mutex<HashMap<String, Option<InputColorMetadata>>>>;

fn probe_video_color_metadata(path: &str) -> Option<InputColorMetadata> {
    static CACHE: ColorMetadataCache = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(value) = cache.lock().ok()?.get(path) {
        return value.clone();
    }
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=color_space,color_primaries,color_transfer,color_range",
            "-of",
            "json",
            path,
        ])
        .output()
        .ok()?;
    let value = if output.status.success() {
        serde_json::from_slice::<serde_json::Value>(&output.stdout)
            .ok()
            .and_then(|json| {
                let stream = json.get("streams")?.as_array()?.first()?;
                Some(InputColorMetadata {
                    matrix: stream.get("color_space")?.as_str()?.to_owned(),
                    primaries: stream.get("color_primaries")?.as_str()?.to_owned(),
                    transfer: stream.get("color_transfer")?.as_str()?.to_owned(),
                    range: stream
                        .get("color_range")
                        .and_then(|value| value.as_str())
                        .unwrap_or("unknown")
                        .to_owned(),
                })
            })
    } else {
        None
    };
    if let Ok(mut cache) = cache.lock() {
        cache.insert(path.to_owned(), value.clone());
    }
    value
}

fn color_token<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    if value
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '-')
    {
        value
    } else {
        fallback
    }
}

fn color_range_token(value: &str) -> &str {
    match value {
        "pc" | "full" => "full",
        "tv" | "limited" | "mpeg" => "limited",
        _ => "limited",
    }
}

pub(crate) fn input_color_normalize_filter(clip: &Clip, config: &ExportConfig) -> Option<String> {
    if !matches!(clip.asset.media_type, crate::model::AssetType::Video) {
        return None;
    }
    let metadata = probe_video_color_metadata(&clip.asset.path)?;
    let matrix = color_token(&metadata.matrix, "bt709");
    let primaries = color_token(&metadata.primaries, "bt709");
    let transfer = color_token(&metadata.transfer, "bt709");
    let range = color_range_token(&metadata.range);
    if matrix == "unknown" || primaries == "unknown" || transfer == "unknown" {
        return None;
    }
    let hdr_transfer = matches!(transfer, "smpte2084" | "arib-std-b67");
    if hdr_transfer && config.tone_map_hdr {
        return Some(format!(
            "setparams=color_primaries={primaries}:color_trc={transfer}:colorspace={matrix},zscale=rangein={range}:transfer=linear:npl=100,tonemap=hable,zscale=transfer=bt709:matrix=bt709:primaries=bt709:range=limited"
        ));
    }
    if !hdr_transfer
        && (matrix != "bt709" || primaries != "bt709" || transfer != "bt709" || range != "limited")
    {
        return Some(format!(
            "zscale=matrixin={matrix}:primariesin={primaries}:transferin={transfer}:rangein={range}:matrix=bt709:primaries=bt709:transfer=bt709:range=limited"
        ));
    }
    None
}

fn probe_has_audio(path: &str) -> Result<bool, ExportError> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_type",
            "-of",
            "csv=p=0",
            path,
        ])
        .output()
        .map_err(ExportError::Spawn)?;
    if !output.status.success() {
        return Err(ExportError::Ffprobe {
            path: path.into(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().into(),
        });
    }
    Ok(!output.stdout.is_empty())
}

fn run_ffmpeg(args: &[String], context: &str) -> Result<(), ExportError> {
    if std::env::var_os("RUSTCUT_FFMPEG_TRACE").is_some() {
        eprintln!("ffmpeg[{context}]: {}", args.join(" "));
    }
    let output = Command::new("ffmpeg")
        .args(args)
        .output()
        .map_err(ExportError::Spawn)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(ExportError::Ffmpeg {
            context: context.into(),
            stderr: summarize_ffmpeg_error(&String::from_utf8_lossy(&output.stderr)),
        })
    }
}

fn run_ffmpeg_cancelled(
    args: &[String],
    context: &str,
    cancelled: Option<Arc<AtomicBool>>,
) -> Result<(), ExportError> {
    if std::env::var_os("RUSTCUT_FFMPEG_TRACE").is_some() {
        eprintln!("ffmpeg[{context}]: {}", args.join(" "));
    }
    let mut child = Command::new("ffmpeg")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(ExportError::Spawn)?;
    let mut stderr_pipe = child.stderr.take();
    let stderr_reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(pipe) = stderr_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    });
    let mut was_cancelled = false;
    loop {
        if export_cancelled(cancelled.as_ref()) {
            was_cancelled = true;
            let _ = child.kill();
            break;
        }
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(error) => return Err(ExportError::Spawn(error)),
        }
    }
    let status = child.wait().map_err(ExportError::Spawn)?;
    let stderr = stderr_reader
        .join()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    if was_cancelled {
        return Err(ExportError::Cancelled);
    }
    if status.success() {
        Ok(())
    } else {
        Err(ExportError::Ffmpeg {
            context: context.into(),
            stderr: summarize_ffmpeg_error(&stderr),
        })
    }
}


fn summarize_ffmpeg_error(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().collect();
    let meaningful: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            (lower.contains("error")
                || lower.contains("invalid")
                || lower.contains("failed")
                || lower.contains("not divisible")
                || lower.contains("no such")
                || lower.contains("unsupported")
                || lower.contains("conversion")
                || lower.contains("does not")
                || lower.contains("do not match"))
                && !lower.contains("error resilience")
                && !lower.contains("error concealment")
        })
        .collect();
    let summary = if meaningful.is_empty() {
        tail(stderr, 600)
    } else {
        meaningful.join(
            "
",
        )
    };
    tail(&summary, 1600)
}

fn number_param(params: &serde_json::Value, key: &str, default: f64) -> f64 {
    params
        .get(key)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(default)
}

fn format_number(value: f64) -> String {
    let mut s = format!("{value:.6}");
    while s.contains('.') && s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if s == "-0" { "0".into() } else { s }
}

fn quantize_frames(duration: f64, frame_rate: f64) -> f64 {
    (duration * frame_rate).round().max(1.0) / frame_rate
}

fn format_time(value: f64) -> String {
    format!("{value:.6}")
}

fn escape_filter_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "\\\\")
        .replace(':', "\\:")
        .replace('\'', "\\'")
}

fn escape_concat_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "\\\\")
        .replace('\'', "\\'")
}

fn tail(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        text.to_string()
    } else {
        text[text.len() - max_bytes..].to_string()
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellable_ffmpeg_runner_kills_active_encode() {
        let args = vec![
            "-hide_banner".to_string(),
            "-loglevel".to_string(),
            "error".to_string(),
            "-f".to_string(),
            "lavfi".to_string(),
            "-i".to_string(),
            "color=c=red:size=64x64:rate=10".to_string(),
            "-f".to_string(),
            "null".to_string(),
            "-".to_string(),
        ];
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel_writer = cancelled.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(120));
            cancel_writer.store(true, Ordering::Relaxed);
        });
        let started = std::time::Instant::now();
        let result = run_ffmpeg_cancelled(&args, "cancellation test", Some(cancelled));
        assert!(matches!(result, Err(ExportError::Cancelled)));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(3),
            "cancelled ffmpeg should be killed promptly"
        );
    }
}
