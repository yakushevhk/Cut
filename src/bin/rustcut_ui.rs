#![allow(clippy::collapsible_if)]

use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, Stroke, Vec2};
use rustcut::animation::sample_keyframes;
use rustcut::audio::{
    audio_cache_path, export_audio_mix_with_options, project_revision, render_audio_mix,
};
use rustcut::audio_playback::AudioPlayback;
use rustcut::captions::{Caption, parse_srt, parse_vtt, write_srt, write_vtt};
use rustcut::commands::{Command, CommandEngine};
use rustcut::media::{MediaInfo, extract_waveform, measure_integrated_loudness, probe_media};
use rustcut::model::{
    AssetRef, AssetType, BlendMode, Clip, Crop, Easing, Effect, EffectKind, FitMode, Keyframe,
    KeyframeTrack, Marker, Mask, MaskKind, Project, TextAlign, TextStyle, Track, TrackKind,
    Transform, Transition, TransitionKind,
};
use rustcut::render::{
    ExportConfig, ExportProgress, ExportReport, PreviewStream,
    export_project_gpu_with_config_cancelled, export_project_with_config_cancelled,
    render_preview_ppm, start_primary_preview_stream,
};
use serde_json::json;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};

fn main() -> eframe::Result {
    let project_path = std::env::args().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Rustcut")
            .with_inner_size([1280.0, 800.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Rustcut",
        options,
        Box::new(move |creation_context| {
            apply_total_black_egui_theme(&creation_context.egui_ctx);
            let mut app = RustcutApp::default();
            if let Some(path) = project_path {
                app.open_project(path);
            }
            Ok(Box::new(app))
        }),
    )
}

/// Shared total-black shell for the legacy research interface. The primary
/// Studio UI has a fully custom theme; this keeps the older egui surface
/// consistent instead of leaving it on egui's gray default chrome.
fn apply_total_black_egui_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    let black = Color32::BLACK;
    let panel = Color32::from_gray(4);
    let control = Color32::from_gray(14);
    let control_hover = Color32::from_gray(26);
    let control_active = Color32::from_gray(34);
    let stroke = Color32::from_gray(42);
    let text = Color32::from_gray(226);
    let phosphor = Color32::from_rgb(86, 218, 128);

    visuals.panel_fill = black;
    visuals.window_fill = panel;
    visuals.extreme_bg_color = black;
    visuals.faint_bg_color = Color32::from_gray(8);
    visuals.code_bg_color = Color32::from_gray(18);
    visuals.window_stroke = Stroke::new(1.0_f32, stroke);
    visuals.window_corner_radius = egui::CornerRadius::same(14);
    visuals.menu_corner_radius = egui::CornerRadius::same(12);
    visuals.hyperlink_color = phosphor;
    visuals.selection.bg_fill = Color32::from_rgb(18, 92, 48);
    visuals.selection.stroke = Stroke::new(1.0_f32, phosphor);
    visuals.text_cursor.stroke = Stroke::new(2.0_f32, phosphor);

    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = egui::CornerRadius::same(9);
        widget.bg_stroke = Stroke::new(1.0_f32, stroke);
        widget.fg_stroke = Stroke::new(1.0_f32, text);
        widget.bg_fill = control;
        widget.weak_bg_fill = control;
    }
    visuals.widgets.noninteractive.bg_fill = panel;
    visuals.widgets.noninteractive.weak_bg_fill = panel;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Color32::from_gray(150));
    visuals.widgets.hovered.bg_fill = control_hover;
    visuals.widgets.hovered.weak_bg_fill = control_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, phosphor);
    visuals.widgets.active.bg_fill = control_active;
    visuals.widgets.active.weak_bg_fill = control_active;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, phosphor);
    visuals.widgets.open.bg_fill = panel;
    visuals.widgets.open.weak_bg_fill = control_hover;

    ctx.set_visuals(visuals);
}

type MotionTrackReceiver = Receiver<Result<(String, Vec<KeyframeTrack>, bool, bool, f64), String>>;
type BeatTrackReceiver = Receiver<Result<(String, Vec<f64>), String>>;
type SilenceTrackReceiver = Receiver<Result<(String, Vec<(f64, f64)>), String>>;
type SceneTrackReceiver = Receiver<Result<(String, Vec<f64>), String>>;

#[derive(Clone)]
struct AttributeClipboard {
    transform: Transform,
    opacity: f64,
    volume: f64,
    pan: f64,
    fit_mode: FitMode,
    crop: Crop,
    mask: Option<Mask>,
    blend_mode: BlendMode,
    effects: Vec<Effect>,
    keyframes: Vec<KeyframeTrack>,
    text_style: Option<TextStyle>,
}

type AudioSyncReceiver = Receiver<Result<(String, f64), String>>;
type MulticamSyncReceiver = Receiver<Result<Vec<(String, f64)>, String>>;

struct RustcutApp {
    engine: Option<CommandEngine>,
    project_path: String,
    playhead: f64,
    timeline_zoom: f64,
    timeline_view_start: f64,
    snapping_enabled: bool,
    show_help: bool,
    show_settings: bool,
    selected_clip: Option<String>,
    selected_clips: Vec<String>,
    clipboard: Vec<(Clip, String)>,
    attribute_clipboard: Option<AttributeClipboard>,
    effects_clipboard: Vec<Effect>,
    keyframes_clipboard: Vec<KeyframeTrack>,
    effect_template_name: String,
    effect_search: String,
    transition_search: String,
    paste_insert_mode: bool,
    speed_rate_stretch: bool,
    auto_proxy: bool,
    status: String,
    preview_time: f64,
    preview_scale: f64,
    gpu_preview_enabled: bool,
    adaptive_preview: bool,
    show_safe_guides: bool,
    preview_texture: Option<egui::TextureHandle>,
    preview_image: Option<ColorImage>,
    preview_cache: HashMap<(u64, u64, u64, bool), ColorImage>,
    preview_cache_order: std::collections::VecDeque<(u64, u64, u64, bool)>,
    export_path: String,
    export_video_codec: String,
    export_pixel_format: String,
    export_color_space: String,
    export_normalize_audio: bool,
    export_tone_map_hdr: bool,
    export_embed_subtitles: bool,
    export_watermark: String,
    export_fps: String,
    gpu_export: bool,
    export_preset: String,
    export_crf: u8,
    export_audio_codec: String,
    export_audio_bitrate: String,
    export_scale: f64,
    export_width: u32,
    export_height: u32,
    export_aspect: String,
    export_workers: usize,
    export_range_enabled: bool,
    export_range_start: f64,
    export_range_end: f64,
    export_task: Option<Receiver<Result<ExportReport, String>>>,
    batch_export_task: Option<Receiver<Result<Vec<ExportReport>, String>>>,
    export_cancelled: Option<Arc<AtomicBool>>,
    export_progress: Option<Arc<ExportProgress>>,
    import_path: String,
    media_filter: String,
    playing: bool,
    playback_rate: f64,
    loop_playback: bool,
    loop_range_enabled: bool,
    loop_start: f64,
    loop_end: f64,
    preview_task: Option<Receiver<(f64, Option<ColorImage>)>>,
    preview_stream: Option<PreviewStream>,
    preview_stream_revision: Option<u64>,
    preview_stream_buffer: BTreeMap<u64, ColorImage>,
    last_playhead: f64,
    audio_task: Option<Receiver<Result<PathBuf, String>>>,
    audio_task_revision: Option<u64>,
    reverse_audio_task: Option<Receiver<Result<PathBuf, String>>>,
    reverse_audio_revision: Option<u64>,
    pending_play: bool,
    audio_playback: Option<AudioPlayback>,
    scrub_audio: Option<AudioPlayback>,
    scrub_audio_until: Option<std::time::Instant>,
    last_scrub_audio: Option<std::time::Instant>,
    waveforms: HashMap<String, Vec<f64>>,
    waveform_tasks: HashMap<String, Receiver<Result<Vec<f64>, String>>>,
    waveform_failures: std::collections::HashSet<String>,
    loudness: HashMap<String, f64>,
    loudness_tasks: HashMap<String, Receiver<Result<f64, String>>>,
    loudness_failures: std::collections::HashSet<String>,
    voiceover_recording: Option<(Child, PathBuf)>,
    thumbnail_textures: HashMap<String, egui::TextureHandle>,
    thumbnail_tasks: HashMap<String, Receiver<Result<ColorImage, String>>>,
    proxy_tasks: HashMap<String, Receiver<Result<PathBuf, String>>>,
    motion_track_tasks: HashMap<String, MotionTrackReceiver>,
    caption_task: Option<Receiver<Result<Vec<Caption>, String>>>,
    beat_task: Option<BeatTrackReceiver>,
    silence_task: Option<SilenceTrackReceiver>,
    scene_task: Option<SceneTrackReceiver>,
    scene_threshold: f64,
    audio_sync_task: Option<AudioSyncReceiver>,
    multicam_sync_task: Option<MulticamSyncReceiver>,
    loudness_task: Option<Receiver<Result<f64, String>>>,
    project_loudness: Option<f64>,
    tts_task: Option<Receiver<Result<String, String>>>,
    motion_pick_enabled: bool,
    motion_center: Option<(f64, f64)>,
    planar_width: f64,
    planar_height: f64,
    motion_track_mask: bool,
    motion_position_only: bool,
    silence_threshold_db: f64,
    silence_min_duration: f64,
    media_info_cache: HashMap<String, MediaInfo>,
    media_info_errors: HashMap<String, String>,
    navigation_stack: Vec<PathBuf>,
    autosave_revision: Option<u64>,
    last_autosave: std::time::Instant,
}

impl Default for RustcutApp {
    fn default() -> Self {
        Self {
            engine: None,
            project_path: "out/demo.project.json".into(),
            playhead: 0.0,
            timeline_zoom: 1.0,
            timeline_view_start: 0.0,
            snapping_enabled: true,
            show_help: false,
            show_settings: false,
            selected_clip: None,
            selected_clips: Vec::new(),
            clipboard: Vec::new(),
            attribute_clipboard: None,
            effects_clipboard: Vec::new(),
            keyframes_clipboard: Vec::new(),
            effect_template_name: "template".into(),
            effect_search: String::new(),
            transition_search: String::new(),
            paste_insert_mode: false,
            speed_rate_stretch: true,
            auto_proxy: true,
            status: "open a project file or start with out/demo.project.json".into(),
            preview_time: -1.0,
            preview_scale: 0.5,
            gpu_preview_enabled: true,
            adaptive_preview: true,
            show_safe_guides: false,
            preview_texture: None,
            preview_image: None,
            preview_cache: HashMap::new(),
            preview_cache_order: std::collections::VecDeque::new(),
            export_path: "out/export.mp4".into(),
            export_video_codec: "libx264".into(),
            export_pixel_format: "yuv420p".into(),
            export_color_space: "bt709".into(),
            export_normalize_audio: false,
            export_tone_map_hdr: true,
            export_embed_subtitles: false,
            export_watermark: String::new(),
            export_fps: String::new(),
            gpu_export: false,
            export_preset: "veryfast".into(),
            export_crf: 20,
            export_audio_codec: "aac".into(),
            export_audio_bitrate: "160k".into(),
            export_scale: 1.0,
            export_width: 0,
            export_height: 0,
            export_aspect: "original".into(),
            export_workers: std::thread::available_parallelism()
                .map(|parallelism| parallelism.get().clamp(2, 8))
                .unwrap_or(2),
            export_range_enabled: false,
            export_range_start: 0.0,
            export_range_end: 5.0,
            export_task: None,
            batch_export_task: None,
            export_cancelled: None,
            export_progress: None,
            import_path: String::new(),
            media_filter: String::new(),
            playing: false,
            playback_rate: 1.0,
            loop_playback: false,
            loop_range_enabled: false,
            loop_start: 0.0,
            loop_end: 0.0,
            preview_task: None,
            preview_stream: None,
            preview_stream_revision: None,
            preview_stream_buffer: BTreeMap::new(),
            last_playhead: 0.0,
            audio_task: None,
            audio_task_revision: None,
            reverse_audio_task: None,
            reverse_audio_revision: None,
            pending_play: false,
            audio_playback: None,
            scrub_audio: None,
            scrub_audio_until: None,
            last_scrub_audio: None,
            waveforms: HashMap::new(),
            waveform_tasks: HashMap::new(),
            waveform_failures: std::collections::HashSet::new(),
            loudness_failures: std::collections::HashSet::new(),
            loudness: HashMap::new(),
            loudness_tasks: HashMap::new(),
            voiceover_recording: None,
            thumbnail_textures: HashMap::new(),
            thumbnail_tasks: HashMap::new(),
            proxy_tasks: HashMap::new(),
            motion_track_tasks: HashMap::new(),
            caption_task: None,
            beat_task: None,
            silence_task: None,
            scene_task: None,
            scene_threshold: 0.28,
            audio_sync_task: None,
            multicam_sync_task: None,
            loudness_task: None,
            project_loudness: None,
            tts_task: None,
            motion_pick_enabled: false,
            motion_center: None,
            planar_width: 0.36,
            planar_height: 0.36,
            motion_track_mask: false,
            motion_position_only: false,
            silence_threshold_db: -35.0,
            silence_min_duration: 0.45,
            media_info_cache: HashMap::new(),
            media_info_errors: HashMap::new(),
            navigation_stack: Vec::new(),
            autosave_revision: None,
            last_autosave: std::time::Instant::now(),
        }
    }
}

impl RustcutApp {
    fn preview_cache_key(&self, project: &Project, time: f64, gpu: bool) -> (u64, u64, u64, bool) {
        let revision = project_revision(project);
        let frame_step = (time * project.frame_rate.max(1.0) * 2.0).round().max(0.0) as u64;
        let scale_bits = self.effective_preview_scale().to_bits();
        (revision, frame_step, scale_bits, gpu)
    }

    fn cache_preview_frame(&mut self, key: (u64, u64, u64, bool), image: &ColorImage) {
        if self.preview_cache.contains_key(&key) {
            return;
        }
        self.preview_cache.insert(key, image.clone());
        self.preview_cache_order.push_back(key);
        while self.preview_cache_order.len() > 48 {
            if let Some(oldest) = self.preview_cache_order.pop_front() {
                self.preview_cache.remove(&oldest);
            }
        }
    }

    fn export_current_frame_gpu(&mut self) {
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG image", &["png"])
            .set_file_name("gpu-frame.png")
            .save_file()
        else {
            return;
        };
        match rustcut::gpu::render_project_gpu_preview(&project, self.playhead, 1.0) {
            Ok(frame) => {
                let raw_path = path.with_extension(format!("gpu-{}.raw", std::process::id()));
                let result = std::fs::write(&raw_path, &frame.rgba)
                    .map_err(|error| error.to_string())
                    .and_then(|_| {
                        let output = ProcessCommand::new("ffmpeg")
                            .args([
                                "-hide_banner",
                                "-loglevel",
                                "error",
                                "-y",
                                "-f",
                                "rawvideo",
                                "-pix_fmt",
                                "rgba",
                                "-s",
                                &format!("{}x{}", frame.width, frame.height),
                                "-i",
                                &raw_path.to_string_lossy(),
                                "-frames:v",
                                "1",
                            ])
                            .arg(&path)
                            .output()
                            .map_err(|error| error.to_string())?;
                        if output.status.success() {
                            Ok(())
                        } else {
                            Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
                        }
                    });
                let _ = std::fs::remove_file(&raw_path);
                match result {
                    Ok(()) => self.status = "GPU frame exported".into(),
                    Err(error) => self.status = format!("GPU frame encode failed: {error}"),
                }
            }
            Err(error) => self.status = format!("GPU frame render unavailable: {error}"),
        }
    }

    fn open_project(&mut self, path: PathBuf) {
        match Project::load_json(&path) {
            Ok(project) => {
                self.project_path = path.to_string_lossy().into_owned();
                self.engine = Some(CommandEngine::new(project));
                self.selected_clip = None;
                self.playhead = 0.0;
                self.timeline_zoom = 1.0;
                self.timeline_view_start = 0.0;
                self.autosave_revision = None;
                self.last_autosave = std::time::Instant::now();
                self.preview_time = -1.0;
                self.playing = false;
                self.pending_play = false;
                self.audio_playback = None;
                self.preview_stream = None;
                self.preview_stream_buffer.clear();
                self.status = "project loaded".into();
            }
            Err(error) => self.status = format!("failed to open project: {error}"),
        }
    }

    fn execute(&mut self, command: Command) {
        if let Some(engine) = &mut self.engine {
            match engine.execute(command) {
                Ok(()) => {
                    self.audio_playback = None;
                    self.preview_stream = None;
                    self.preview_stream_buffer.clear();
                    self.status = "edit applied".into();
                }
                Err(error) => self.status = format!("edit rejected: {error}"),
            }
        }
    }

    fn autosave_path(&self) -> String {
        format!("{}.autosave.json", self.project_path)
    }

    fn recover_autosave(&mut self) {
        let path = self.autosave_path();
        match Project::load_json(&path) {
            Ok(project) => {
                self.engine = Some(CommandEngine::new(project));
                self.autosave_revision = None;
                self.playhead = 0.0;
                self.selected_clip = None;
                self.preview_texture = None;
                self.preview_stream = None;
                self.playing = false;
                self.pending_play = false;
                self.audio_playback = None;
                self.status = format!("recovered autosave from {path}");
            }
            Err(error) => self.status = format!("autosave recovery failed: {error}"),
        }
    }

    fn project_backup_dir(&self) -> PathBuf {
        PathBuf::from(&self.project_path)
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(".rustcut-backups")
    }

    fn save_project(&mut self) {
        if let Some(project) = self.project() {
            match project.save_json(&self.project_path) {
                Ok(()) => {
                    let backup_dir = self.project_backup_dir();
                    if std::fs::create_dir_all(&backup_dir).is_ok() {
                        let stem = PathBuf::from(&self.project_path)
                            .file_stem()
                            .and_then(|value| value.to_str())
                            .unwrap_or("project")
                            .chars()
                            .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
                            .collect::<String>();
                        let timestamp = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|duration| duration.as_secs())
                            .unwrap_or(0);
                        let backup = backup_dir.join(format!("{stem}-{timestamp}.json"));
                        let _ = std::fs::copy(&self.project_path, backup);
                        if let Ok(mut entries) = std::fs::read_dir(&backup_dir).map(|entries| {
                            entries
                                .flatten()
                                .map(|entry| entry.path())
                                .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
                                .collect::<Vec<_>>()
                        }) {
                            entries.sort();
                            while entries.len() > 20 {
                                let remove = entries.remove(0);
                                let _ = std::fs::remove_file(remove);
                            }
                        }
                    }
                    self.status = "project saved with backup snapshot".into()
                }
                Err(error) => self.status = format!("save failed: {error}"),
            }
        }
    }

    fn cut_selected_clip_at_beats(&mut self) {
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let Some(clip_id) = self.selected_clip.clone().or_else(|| {
            project.primary_video_track().and_then(|track| {
                track
                    .clips
                    .iter()
                    .find(|clip| clip.timeline_start <= self.playhead && self.playhead < clip.end())
                    .map(|clip| clip.id.clone())
            })
        }) else {
            self.status = "select a clip to cut at beats".into();
            return;
        };
        let Some((_, clip)) = project.find_clip(&clip_id) else {
            self.status = "clip no longer exists".into();
            return;
        };
        let mut times = project
            .markers
            .iter()
            .filter(|marker| marker.name.starts_with('B'))
            .map(|marker| marker.time)
            .filter(|time| *time > clip.timeline_start + 0.02 && *time < clip.end() - 0.02)
            .collect::<Vec<_>>();
        times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        times.dedup_by(|a, b| (*a - *b).abs() < 0.02);
        times.truncate(80);
        if times.is_empty() {
            self.status = "no beat markers inside selected clip".into();
            return;
        }
        let mut commands = Vec::new();
        let mut current_id = clip_id.clone();
        for (index, time) in times.iter().enumerate() {
            let left_id = unique_id("beat-left");
            let right_id = unique_id("beat-right");
            commands.push(Command::SplitClip {
                clip_id: current_id,
                at: *time,
                left_id,
                right_id: right_id.clone(),
            });
            current_id = right_id;
            let _ = index;
        }
        let count = commands.len();
        self.execute(Command::Batch { commands });
        self.status = format!("cut selected clip at {count} beat markers");
    }

    fn measure_project_loudness(&mut self) {
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        if self.loudness_task.is_some() {
            self.status = "project loudness measurement already running".into();
            return;
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = render_audio_mix(&project, "out/.cache")
                .map_err(|error| error.to_string())
                .and_then(|path| {
                    measure_integrated_loudness(path).map_err(|error| error.to_string())
                });
            let _ = sender.send(result);
        });
        self.loudness_task = Some(receiver);
        self.status = "measuring project loudness...".into();
    }

    fn detect_audio_beats(&mut self) {
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let Some((track, clip)) = project
            .tracks
            .iter()
            .filter(|track| track.kind == TrackKind::Audio)
            .flat_map(|track| track.clips.iter().map(move |clip| (track, clip)))
            .find(|(_, clip)| {
                clip.asset.media_type == AssetType::Audio
                    && clip.timeline_start <= self.playhead
                    && self.playhead < clip.end()
            })
            .or_else(|| {
                project
                    .tracks
                    .iter()
                    .filter(|track| track.kind == TrackKind::Audio)
                    .flat_map(|track| track.clips.iter().map(move |clip| (track, clip)))
                    .find(|(_, clip)| clip.asset.media_type == AssetType::Audio)
            })
        else {
            self.status = "no audio clip available for beat detection".into();
            return;
        };
        let _ = track;
        if self.beat_task.is_some() {
            self.status = "beat detection already running".into();
            return;
        }
        let path = clip.asset.path.clone();
        let clip_id = clip.id.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = detect_beat_times(&path).map(|times| (clip_id, times));
            let _ = sender.send(result);
        });
        self.beat_task = Some(receiver);
        self.status = "detecting audio beats...".into();
    }

    fn apply_detected_beats(&mut self, clip_id: String, times: Vec<f64>) {
        let Some(project) = self.project().cloned() else {
            return;
        };
        let Some((_, clip)) = project.find_clip(&clip_id) else {
            self.status = "beat source clip no longer exists".into();
            return;
        };
        let speed = clip.speed.max(0.000_001);
        let mut commands = Vec::new();
        let mut count = 0usize;
        for source_time in times {
            let local_time = if clip.reverse {
                (clip.source_out() - source_time) / speed
            } else {
                (source_time - clip.source_in) / speed
            };
            if !(0.0..clip.duration).contains(&local_time) {
                continue;
            }
            count += 1;
            commands.push(Command::AddMarker {
                marker: Marker {
                    id: unique_id("beat"),
                    name: format!("B{count}"),
                    time: clip.timeline_start + local_time,
                    color: "#22d3ee".into(),
                },
            });
            if count >= 200 {
                break;
            }
        }
        if commands.is_empty() {
            self.status = "no beats detected in clip range".into();
        } else {
            let total = commands.len();
            self.execute(Command::Batch { commands });
            self.status = format!("added {total} beat markers");
        }
    }

    fn open_compound_clip(&mut self, clip: &Clip) {
        if clip.asset.media_type != AssetType::Compound {
            return;
        }
        let path = PathBuf::from(&clip.asset.path);
        if !path.exists() {
            self.status = "compound project file is missing".into();
            return;
        }
        self.navigation_stack
            .push(PathBuf::from(self.project_path.clone()));
        self.open_project(path);
        self.status = "editing nested compound; use back to return".into();
    }

    fn navigate_back(&mut self) {
        if let Some(path) = self.navigation_stack.pop() {
            self.open_project(path);
            self.status = "returned to parent project".into();
        }
    }

    fn toggle_voiceover_recording(&mut self) {
        if let Some((mut child, path)) = self.voiceover_recording.take() {
            if let Some(mut stdin) = child.stdin.take() {
                use std::io::Write;
                let _ = stdin.write_all(b"q");
                let _ = stdin.flush();
            }
            let _ = child.wait();
            if path.exists() && std::fs::metadata(&path).is_ok_and(|meta| meta.len() > 44) {
                self.import_path = path.to_string_lossy().into_owned();
                self.import_media_clip();
                self.status = "voiceover imported".into();
            } else {
                self.status = "voiceover recording was empty or unavailable".into();
            }
            return;
        }
        let cache_dir = cache_directory("voiceovers");
        if std::fs::create_dir_all(&cache_dir).is_err() {
            self.status = "voiceover cache unavailable".into();
            return;
        }
        let path = cache_dir.join(format!(
            "voiceover-{}.wav",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_millis())
                .unwrap_or(0)
        ));
        let child = ProcessCommand::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "pulse",
                "-i",
                "default",
                "-ac",
                "2",
                "-ar",
                "48000",
            ])
            .arg(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match child {
            Ok(child) => {
                self.voiceover_recording = Some((child, path));
                self.status = "recording voiceover; press stop when done".into();
            }
            Err(error) => self.status = format!("voiceover recording failed: {error}"),
        }
    }

    fn export_current_frame(&mut self) {
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG image", &["png"])
            .set_file_name("frame.png")
            .save_file()
        else {
            return;
        };
        match render_preview_ppm(&project, self.playhead, &ExportConfig::default()) {
            Ok(ppm) => {
                let temporary = path.with_extension(format!(
                    "snapshot-{}-{}.ppm",
                    std::process::id(),
                    (self.playhead * 1000.0).round() as u64
                ));
                let result = std::fs::write(&temporary, ppm)
                    .map_err(|error| error.to_string())
                    .and_then(|_| {
                        let output = ProcessCommand::new("ffmpeg")
                            .args(["-hide_banner", "-loglevel", "error", "-y"])
                            .arg(&temporary)
                            .arg(&path)
                            .output()
                            .map_err(|error| error.to_string())?;
                        if output.status.success() {
                            Ok(())
                        } else {
                            Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
                        }
                    });
                let _ = std::fs::remove_file(&temporary);
                self.status = match result {
                    Ok(()) => format!("frame exported to {}", path.display()),
                    Err(error) => format!("frame export failed: {error}"),
                };
            }
            Err(error) => self.status = format!("frame render failed: {error}"),
        }
    }

    fn effective_preview_scale(&self) -> f64 {
        if self.adaptive_preview && self.playing {
            self.preview_scale.min(0.5)
        } else {
            self.preview_scale
        }
    }

    fn configured_export(&self) -> ExportConfig {
        ExportConfig {
            video_codec: self.export_video_codec.clone(),
            pixel_format: self.export_pixel_format.clone(),
            color_space: self.export_color_space.clone(),
            preset: self.export_preset.clone(),
            crf: self.export_crf,
            audio_codec: self.export_audio_codec.clone(),
            audio_bitrate: self.export_audio_bitrate.clone(),
            export_start: self.export_range_enabled.then_some(self.export_range_start),
            export_end: self.export_range_enabled.then_some(self.export_range_end),
            preview_scale: self.export_scale,
            output_size: (self.export_width > 0 && self.export_height > 0)
                .then_some((self.export_width, self.export_height)),
            output_aspect: match self.export_aspect.as_str() {
                "square" => Some((1, 1)),
                "vertical" => Some((9, 16)),
                "portrait" => Some((4, 5)),
                _ => None,
            },
            render_workers: self.export_workers,
            normalize_audio: self.export_normalize_audio,
            tone_map_hdr: self.export_tone_map_hdr,
            embed_subtitles: self.export_embed_subtitles,
            watermark_text: {
                let text = self.export_watermark.trim();
                if text.is_empty() {
                    None
                } else {
                    Some(text.to_string())
                }
            },
            output_fps: self.export_fps.trim().parse::<f64>().ok().filter(|fps| *fps > 0.0),
            stream_copy: false,
        }
    }

    fn start_export(&mut self) {
        if self.export_task.is_some() {
            return;
        }
        if let Some(project) = self.project().cloned() {
            let output = self.export_path.clone();
            let config = self.configured_export();
            let (sender, receiver) = mpsc::channel();
            let cancelled = Arc::new(AtomicBool::new(false));
            let thread_cancelled = cancelled.clone();
            let progress = Arc::new(ExportProgress::default());
            let thread_progress = progress.clone();
            let gpu_export = self.gpu_export;
            std::thread::spawn(move || {
                let audio_only = PathBuf::from(&output)
                    .extension()
                    .and_then(|value| value.to_str())
                    .is_some_and(|extension| {
                        matches!(
                            extension.to_ascii_lowercase().as_str(),
                            "wav" | "mp3" | "m4a" | "aac"
                        )
                    });
                let is_gif = PathBuf::from(&output)
                    .extension()
                    .and_then(|value| value.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("gif"));
                let result = if is_gif {
                    rustcut::render::export_gif_with_config(&project, &output, &config)
                        .map_err(|error| error.to_string())
                } else if audio_only {
                    export_audio_mix_with_options(
                        &project,
                        &output,
                        &config.audio_codec,
                        &config.audio_bitrate,
                        config.normalize_audio,
                    )
                    .map(|path| ExportReport {
                        stream_copied: false,
                        output: path,
                        rendered_clips: 0,
                        gap_segments: 0,
                        duration_seconds: project.duration(),
                    })
                    .map_err(|error| error.to_string())
                } else if gpu_export {
                    export_project_gpu_with_config_cancelled(
                        &project,
                        &output,
                        &config,
                        Some(thread_cancelled),
                        Some(thread_progress),
                    )
                    .map_err(|error| error.to_string())
                } else {
                    export_project_with_config_cancelled(
                        &project,
                        &output,
                        &config,
                        thread_cancelled,
                        thread_progress,
                    )
                    .map_err(|error| error.to_string())
                };
                let _ = sender.send(result);
            });
            self.export_task = Some(receiver);
            self.export_cancelled = Some(cancelled);
            self.export_progress = Some(progress);
            self.status = "exporting in background...".into();
        }
    }

    fn start_social_batch_export(&mut self) {
        if self.batch_export_task.is_some() || self.export_task.is_some() {
            return;
        }
        let Some(project) = self.project().cloned() else {
            return;
        };
        let output = PathBuf::from(&self.export_path);
        let Some(stem) = output
            .file_stem()
            .and_then(|value| value.to_str())
            .map(str::to_owned)
        else {
            self.status = "export path needs a file name".into();
            return;
        };
        let extension = output
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("mp4")
            .to_string();
        let parent = output
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let base_config = self.configured_export();
        let variants = [
            ("square", Some((1, 1))),
            ("vertical", Some((9, 16))),
            ("portrait", Some((4, 5))),
        ];
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = (|| {
                let mut reports = Vec::new();
                for (name, aspect) in variants {
                    let mut config = base_config.clone();
                    config.output_aspect = aspect;
                    let path = parent.join(format!("{stem}-{name}.{extension}"));
                    reports.push(
                        rustcut::render::export_project_with_config(&project, &path, &config)
                            .map_err(|error| format!("{name}: {error}"))?,
                    );
                }
                Ok(reports)
            })();
            let _ = sender.send(result);
        });
        self.batch_export_task = Some(receiver);
        self.status = "exporting square/vertical/portrait social batch...".into();
    }

    fn split_selected_at_playhead(&mut self) {
        if let Some(selected) = self.selected_clip.clone() {
            self.execute(Command::SplitClip {
                clip_id: selected.clone(),
                at: self.playhead,
                left_id: format!("{selected}-left"),
                right_id: format!("{selected}-right"),
            });
        }
    }

    fn split_all_at_playhead(&mut self) {
        let Some(project) = self.project().cloned() else {
            return;
        };
        let mut commands = Vec::new();
        for track in &project.tracks {
            if track.locked {
                continue;
            }
            for clip in &track.clips {
                if self.playhead > clip.timeline_start && self.playhead < clip.end() {
                    let unique = unique_id("split");
                    commands.push(Command::SplitClip {
                        clip_id: clip.id.clone(),
                        at: self.playhead,
                        left_id: format!("{unique}-left"),
                        right_id: format!("{unique}-right"),
                    });
                }
            }
        }
        if commands.is_empty() {
            self.status = "no unlocked clip under playhead".into();
            return;
        }
        self.execute(Command::Batch { commands });
        self.status = "split all clips at playhead".into();
    }

    fn compound_selected_clip(&mut self) {
        let Some(primary_selected) = self.selected_clip.clone() else {
            return;
        };
        let Some(project) = self.project().cloned() else {
            return;
        };
        let ids = if self.selected_clips.len() > 1 {
            self.selected_clips.clone()
        } else {
            vec![primary_selected.clone()]
        };
        let mut selected = Vec::new();
        for id in ids {
            if let Some((track, clip)) = project.find_clip(&id) {
                selected.push((track.clone(), clip.clone()));
            }
        }
        if selected.is_empty() {
            return;
        }
        selected.sort_by(|left, right| left.1.timeline_start.total_cmp(&right.1.timeline_start));
        let first_start = selected
            .iter()
            .map(|(_, clip)| clip.timeline_start)
            .fold(f64::INFINITY, f64::min);
        let last_end = selected
            .iter()
            .map(|(_, clip)| clip.end())
            .fold(0.0, f64::max);
        let span = (last_end - first_start).max(0.001);
        let Some(path) = rfd::FileDialog::new()
            .add_filter("compound project", &["json"])
            .set_file_name(format!("{primary_selected}.compound.json"))
            .save_file()
        else {
            return;
        };
        let mut nested_project = Project::new(
            format!("{primary_selected}-compound"),
            format!("{} compound", selected[0].1.name),
            project.canvas.width,
            project.canvas.height,
            project.frame_rate,
        );
        nested_project.canvas.background = project.canvas.background.clone();
        for (track, clip) in &selected {
            let nested_track_id = format!("nested-{}", track.id);
            if !nested_project
                .tracks
                .iter()
                .any(|nested_track| nested_track.id == nested_track_id)
            {
                nested_project.tracks.push(Track {
                    id: nested_track_id.clone(),
                    name: track.name.clone(),
                    kind: track.kind,
                    muted: false,
                    visible: true,
                    solo: false,
                    locked: false,
                    volume: 1.0,
                    volume_keyframes: Vec::new(),
                    ducking: 0.0,
                    height: 42.0,
                    clips: Vec::new(),
                });
            }
            let mut nested_clip = clip.clone();
            nested_clip.timeline_start -= first_start;
            if let Some(nested_track) = nested_project
                .tracks
                .iter_mut()
                .find(|nested_track| nested_track.id == nested_track_id)
            {
                nested_track.clips.push(nested_clip);
            }
        }
        if let Err(error) = nested_project.save_json(&path) {
            self.status = format!("compound save failed: {error}");
            return;
        }
        let (first_track, first_clip) = &selected[0];
        let mut outer = first_clip.clone();
        outer.id = unique_id("compound");
        outer.asset.path = path.to_string_lossy().into_owned();
        outer.asset.proxy_path = None;
        outer.asset.media_type = AssetType::Compound;
        outer.timeline_start = first_start;
        outer.duration = span;
        outer.source_in = 0.0;
        outer.speed = 1.0;
        outer.reverse = false;
        outer.transform = Transform::default();
        outer.effects.clear();
        outer.keyframes.clear();
        outer.mask = None;
        outer.transition_out = None;
        outer.name = format!("{} compound", first_clip.name);
        let mut commands: Vec<Command> = selected
            .iter()
            .map(|(_, clip)| Command::RemoveClip {
                clip_id: clip.id.clone(),
            })
            .collect();
        commands.push(Command::AddClip {
            track_id: first_track.id.clone(),
            clip: outer.clone(),
        });
        self.execute(Command::Batch { commands });
        self.selected_clip = Some(outer.id.clone());
        self.selected_clips = vec![outer.id];
        self.status = format!("nested {} clip(s) into compound", selected.len());
    }

    fn auto_split_selected_at_scenes(&mut self) {
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some(project) = self.project().cloned() else {
            return;
        };
        let Some((_, clip)) = project
            .find_clip(&selected)
            .map(|(track, clip)| (track, clip.clone()))
        else {
            return;
        };
        if clip.asset.media_type != AssetType::Video {
            self.status = "select a video clip for scene detection".into();
            return;
        }
        if self.scene_task.is_some() {
            self.status = "scene detection already running".into();
            return;
        }
        let threshold = self.scene_threshold.clamp(0.05, 0.9);
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = (|| {
                let output = ProcessCommand::new("ffmpeg")
                    .args([
                        "-hide_banner",
                        "-i",
                        &clip.asset.path,
                        "-vf",
                        &format!("select='gt(scene,{threshold})',metadata=print"),
                        "-an",
                        "-f",
                        "null",
                        "-",
                    ])
                    .output()
                    .map_err(|error| format!("scene detection failed to start: {error}"))?;
                if !output.status.success() {
                    return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
                }
                let stderr = String::from_utf8_lossy(&output.stderr);
                let mut times = Vec::new();
                for line in stderr.lines() {
                    if let Some(position) = line.find("pts_time:") {
                        let value = line[position + 9..]
                            .split_whitespace()
                            .next()
                            .and_then(|value| value.parse::<f64>().ok());
                        if let Some(source_time) = value {
                            let elapsed = if clip.reverse {
                                clip.source_out() - source_time
                            } else {
                                source_time - clip.source_in
                            };
                            let timeline =
                                clip.timeline_start + elapsed / clip.speed.max(0.000_001);
                            if timeline > clip.timeline_start + 0.05 && timeline < clip.end() - 0.05
                            {
                                times.push(timeline);
                            }
                        }
                    }
                }
                times.sort_by(f64::total_cmp);
                times.dedup_by(|left, right| (*left - *right).abs() < 0.1);
                Ok((selected, times))
            })();
            let _ = sender.send(result);
        });
        self.scene_task = Some(receiver);
        self.status = "detecting scene changes in background...".into();
    }

    fn apply_scene_cuts(&mut self, selected: String, times: Vec<f64>) {
        if times.is_empty() {
            self.status = "no scene cuts detected".into();
            return;
        }
        let mut commands = Vec::new();
        let mut current_id = selected;
        for (index, time) in times.iter().enumerate() {
            let unique = unique_id(&format!("scene-{index}"));
            commands.push(Command::SplitClip {
                clip_id: current_id.clone(),
                at: *time,
                left_id: format!("{unique}-left"),
                right_id: format!("{unique}-right"),
            });
            current_id = format!("{unique}-right");
        }
        self.execute(Command::Batch { commands });
        self.status = format!("split at {} scene cuts", times.len());
    }

    fn copy_selected_attributes(&mut self) {
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some(project) = self.project().cloned() else {
            return;
        };
        let Some((_, clip)) = project.find_clip(&selected) else {
            return;
        };
        self.attribute_clipboard = Some(AttributeClipboard {
            transform: clip.transform.clone(),
            opacity: clip.opacity,
            volume: clip.volume,
            pan: clip.pan,
            fit_mode: clip.fit_mode,
            crop: clip.crop.clone(),
            mask: clip.mask.clone(),
            blend_mode: clip.blend_mode,
            effects: clip.effects.clone(),
            keyframes: clip.keyframes.clone(),
            text_style: clip.text_style.clone(),
        });
        self.status = "clip attributes copied".into();
    }

    fn paste_attributes_to_selection(&mut self) {
        let Some(attributes) = self.attribute_clipboard.clone() else {
            self.status = "copy clip attributes first".into();
            return;
        };
        let targets = if self.selected_clips.is_empty() {
            self.selected_clip.clone().into_iter().collect::<Vec<_>>()
        } else {
            self.selected_clips.clone()
        };
        if targets.is_empty() {
            return;
        }
        let mut commands = Vec::new();
        for clip_id in targets {
            commands.extend([
                Command::SetTransform {
                    clip_id: clip_id.clone(),
                    transform: attributes.transform.clone(),
                },
                Command::SetOpacity {
                    clip_id: clip_id.clone(),
                    opacity: attributes.opacity,
                },
                Command::SetVolume {
                    clip_id: clip_id.clone(),
                    volume: attributes.volume,
                },
                Command::SetPan {
                    clip_id: clip_id.clone(),
                    pan: attributes.pan,
                },
                Command::SetFitMode {
                    clip_id: clip_id.clone(),
                    fit_mode: attributes.fit_mode,
                },
                Command::SetCrop {
                    clip_id: clip_id.clone(),
                    crop: attributes.crop.clone(),
                },
                Command::SetMask {
                    clip_id: clip_id.clone(),
                    mask: attributes.mask.clone(),
                },
                Command::SetBlendMode {
                    clip_id: clip_id.clone(),
                    blend_mode: attributes.blend_mode,
                },
                Command::SetEffects {
                    clip_id: clip_id.clone(),
                    effects: attributes.effects.clone(),
                },
                Command::SetKeyframes {
                    clip_id: clip_id.clone(),
                    keyframes: attributes.keyframes.clone(),
                },
            ]);
            if let Some(style) = &attributes.text_style {
                commands.push(Command::SetTextStyle {
                    clip_id,
                    style: style.clone(),
                });
            }
        }
        self.execute(Command::Batch { commands });
        self.status = "clip attributes pasted".into();
    }

    fn arrange_selected_clips_grid(&mut self) {
        let ids = self.selected_clips.clone();
        if ids.len() < 2 {
            self.status = "select multiple clips to arrange in a grid".into();
            return;
        }
        let Some(project) = self.project().cloned() else {
            return;
        };
        let count = ids.len();
        let columns = (count as f64).sqrt().ceil() as usize;
        let rows = count.div_ceil(columns);
        let width = project.canvas.width as f64;
        let height = project.canvas.height as f64;
        let scale = (1.0 / columns as f64).min(1.0 / rows as f64);
        let mut commands = Vec::new();
        for (index, clip_id) in ids.iter().enumerate() {
            let Some((_, clip)) = project.find_clip(clip_id) else {
                continue;
            };
            let row = index / columns;
            let column = index % columns;
            let mut transform = clip.transform.clone();
            transform.x = (column as f64 + 0.5) * width / columns as f64 - width / 2.0;
            transform.y = (row as f64 + 0.5) * height / rows as f64 - height / 2.0;
            transform.scale_x = scale;
            transform.scale_y = scale;
            commands.push(Command::SetTransform {
                clip_id: clip_id.clone(),
                transform,
            });
        }
        if commands.is_empty() {
            return;
        }
        self.execute(Command::Batch { commands });
        self.status = format!("arranged {count} clips in a {columns}x{rows} grid");
    }

    fn group_selected_clips(&mut self) {
        let ids = if self.selected_clips.is_empty() {
            self.selected_clip.clone().into_iter().collect::<Vec<_>>()
        } else {
            self.selected_clips.clone()
        };
        if ids.len() < 2 {
            self.status = "select at least two clips to group".into();
            return;
        }
        let group_id = unique_id("group");
        self.execute(Command::SetClipGroup {
            clip_ids: ids,
            group_id: Some(group_id),
        });
        self.status = "clips grouped".into();
    }

    fn synchronize_multicam_selected(&mut self) {
        if self.multicam_sync_task.is_some() {
            self.status = "multicam synchronization is already running".into();
            return;
        }
        let ids = if self.selected_clips.is_empty() {
            self.selected_clip.clone().into_iter().collect::<Vec<_>>()
        } else {
            self.selected_clips.clone()
        };
        if ids.len() < 2 {
            self.status = "select at least two angle clips to synchronize".into();
            return;
        }
        let Some(project) = self.project().cloned() else {
            return;
        };
        let track_order = project
            .tracks
            .iter()
            .enumerate()
            .map(|(index, track)| (track.id.clone(), index))
            .collect::<std::collections::HashMap<_, _>>();
        let mut members = ids
            .iter()
            .filter_map(|id| {
                project.find_clip(id).map(|(track, clip)| {
                    (
                        track_order.get(&track.id).copied().unwrap_or(usize::MAX),
                        clip.timeline_start,
                        clip.clone(),
                    )
                })
            })
            .collect::<Vec<_>>();
        members.sort_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then(left.1.total_cmp(&right.1))
                .then(left.2.id.cmp(&right.2.id))
        });
        if members.iter().any(|(_, _, clip)| {
            !matches!(clip.asset.media_type, AssetType::Video | AssetType::Audio) || clip.reverse
        }) {
            self.status = "multicam sync requires forward audio/video angle clips".into();
            return;
        }
        let Some((_, _, reference)) = members.first().cloned() else {
            return;
        };
        let targets = members
            .into_iter()
            .skip(1)
            .map(|(_, _, clip)| clip)
            .collect::<Vec<_>>();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = (|| {
                let mut positions = vec![(reference.id.clone(), reference.timeline_start)];
                for target in &targets {
                    let duration = reference
                        .source_duration()
                        .min(target.source_duration())
                        .clamp(1.0, 30.0);
                    let delay = estimate_audio_delay(
                        &reference.asset.path,
                        reference.source_in,
                        &target.asset.path,
                        target.source_in,
                        duration,
                    )?;
                    positions.push((
                        target.id.clone(),
                        target.timeline_start - delay / target.speed.max(0.000_001),
                    ));
                }
                let minimum = positions
                    .iter()
                    .map(|(_, position)| *position)
                    .fold(0.0f64, f64::min);
                let shift = (-minimum).max(0.0);
                Ok(positions
                    .into_iter()
                    .map(|(id, position)| (id, position + shift))
                    .collect::<Vec<_>>())
            })();
            let _ = sender.send(result);
        });
        self.multicam_sync_task = Some(receiver);
        self.status = "synchronizing multicam audio in background...".into();
    }

    fn multicam_group_selected_clips(&mut self) {
        let ids = if self.selected_clips.is_empty() {
            self.selected_clip.clone().into_iter().collect::<Vec<_>>()
        } else {
            self.selected_clips.clone()
        };
        if ids.len() < 2 {
            self.status = "select at least two angle clips".into();
            return;
        }
        let group_id = unique_id("multicam");
        let Some(project) = self.project().cloned() else {
            return;
        };
        let track_order = project
            .tracks
            .iter()
            .enumerate()
            .map(|(index, track)| (track.id.clone(), index))
            .collect::<std::collections::HashMap<_, _>>();
        let mut members = ids
            .iter()
            .filter_map(|id| {
                project.find_clip(id).map(|(track, clip)| {
                    (
                        track_order.get(&track.id).copied().unwrap_or(usize::MAX),
                        clip.timeline_start,
                        id.clone(),
                        clip.enabled,
                    )
                })
            })
            .collect::<Vec<_>>();
        members.sort_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then(left.1.total_cmp(&right.1))
                .then(left.2.cmp(&right.2))
        });
        let active_index = members
            .iter()
            .position(|(_, _, _, enabled)| *enabled)
            .unwrap_or(0);
        let mut commands = vec![Command::SetClipGroup {
            clip_ids: ids,
            group_id: Some(group_id),
        }];
        for (index, (_, _, clip_id, _)) in members.into_iter().enumerate() {
            commands.push(Command::SetClipEnabled {
                clip_id,
                enabled: index == active_index,
            });
        }
        self.execute(Command::Batch { commands });
        self.status = format!(
            "multicam angles grouped; angle {} active, press 1-9 to cut",
            active_index + 1
        );
    }

    fn multicam_cut(&mut self, angle: usize) {
        let Some(project) = self.project().cloned() else {
            return;
        };
        let at = self.playhead;
        let selected_group = self
            .selected_clip
            .as_deref()
            .and_then(|selected| project.find_clip(selected))
            .and_then(|(_, clip)| clip.group_id.clone())
            .filter(|group| group.starts_with("multicam-"));
        let group_id = selected_group.or_else(|| {
            project
                .tracks
                .iter()
                .flat_map(|track| track.clips.iter())
                .filter(|clip| {
                    clip.timeline_start <= at
                        && at < clip.end()
                        && clip
                            .group_id
                            .as_deref()
                            .is_some_and(|group| group.starts_with("multicam-"))
                })
                .filter_map(|clip| clip.group_id.clone())
                .next()
        });
        let Some(group_id) = group_id else {
            self.status = "no multicam group at playhead".into();
            return;
        };
        let track_order = project
            .tracks
            .iter()
            .enumerate()
            .map(|(index, track)| (track.id.clone(), index + 1))
            .collect::<std::collections::HashMap<_, _>>();
        let mut members = Vec::new();
        for track in &project.tracks {
            for clip in &track.clips {
                if clip.group_id.as_deref() == Some(group_id.as_str())
                    && clip.timeline_start <= at + 0.000_001
                    && at < clip.end() + 0.000_001
                {
                    members.push((track.id.clone(), clip.clone()));
                }
            }
        }
        if members.is_empty() {
            self.status = "no multicam angle covers the playhead".into();
            return;
        }
        members.sort_by_key(|(track_id, clip)| {
            (
                track_order.get(track_id).copied().unwrap_or(usize::MAX),
                clip.timeline_start as i64,
                clip.id.clone(),
            )
        });
        let mut commands = Vec::new();
        for (index, (_, clip)) in members.iter().enumerate() {
            let ordinal = index + 1;
            let enabled = ordinal == angle;
            if at > clip.timeline_start + 0.000_001 && at < clip.end() - 0.000_001 {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|duration| duration.as_nanos())
                    .unwrap_or(0);
                let safe = clip
                    .id
                    .chars()
                    .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
                    .collect::<String>();
                let left_id = format!("mc-{safe}-l-{nanos}");
                let right_id = format!("mc-{safe}-r-{nanos}");
                commands.push(Command::SplitClip {
                    clip_id: clip.id.clone(),
                    at,
                    left_id,
                    right_id: right_id.clone(),
                });
                commands.push(Command::SetClipEnabled {
                    clip_id: right_id,
                    enabled,
                });
            } else if at >= clip.timeline_start - 0.000_001 && at < clip.end() {
                commands.push(Command::SetClipEnabled {
                    clip_id: clip.id.clone(),
                    enabled,
                });
            }
        }
        if commands.is_empty() {
            self.status = "multicam cut is outside angle ranges".into();
            return;
        }
        self.execute(Command::Batch { commands });
        self.status = format!("multicam angle {angle} active");
    }

    fn ungroup_selected_clips(&mut self) {
        let ids = if self.selected_clips.is_empty() {
            self.selected_clip.clone().into_iter().collect::<Vec<_>>()
        } else {
            self.selected_clips.clone()
        };
        if ids.is_empty() {
            return;
        }
        self.execute(Command::SetClipGroup {
            clip_ids: ids,
            group_id: None,
        });
        self.status = "clips ungrouped".into();
    }

    fn set_selected_clips_enabled(&mut self, enabled: bool) {
        let ids = if self.selected_clips.is_empty() {
            self.selected_clip.clone().into_iter().collect::<Vec<_>>()
        } else {
            self.selected_clips.clone()
        };
        if ids.is_empty() {
            return;
        }
        let commands = ids
            .into_iter()
            .map(|clip_id| Command::SetClipEnabled { clip_id, enabled })
            .collect();
        self.execute(Command::Batch { commands });
        self.status = if enabled {
            "clips enabled".into()
        } else {
            "clips disabled".into()
        };
    }

    fn apply_ken_burns(&mut self, variant: &str) {
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some(clip) = self
            .project()
            .and_then(|project| project.find_clip(&selected))
            .map(|(_, clip)| clip.clone())
        else {
            return;
        };
        if !matches!(clip.asset.media_type, AssetType::Image | AssetType::Video) {
            self.status = "select an image or video clip for pan/zoom".into();
            return;
        }
        let duration = clip.duration.max(0.01);
        let (start_scale, end_scale, start_x, end_x, start_y, end_y) = match variant {
            "out" => (1.15, 1.0, 24.0, 0.0, -12.0, 0.0),
            "right" => (1.08, 1.08, -36.0, 36.0, 0.0, 0.0),
            "up" => (1.08, 1.08, 0.0, 0.0, 28.0, -28.0),
            _ => (1.0, 1.15, 0.0, -24.0, 0.0, 12.0),
        };
        let point = |time, value| Keyframe {
            time,
            value,
            easing: Easing::Linear,
            bezier: None,
        };
        let mut keyframes = clip.keyframes.clone();
        keyframes.retain(|track| {
            !matches!(
                track.property.as_str(),
                "transform.x" | "transform.y" | "transform.scale_x" | "transform.scale_y"
            )
        });
        keyframes.extend([
            KeyframeTrack {
                property: "transform.x".into(),
                points: vec![point(0.0, start_x), point(duration, end_x)],
            },
            KeyframeTrack {
                property: "transform.y".into(),
                points: vec![point(0.0, start_y), point(duration, end_y)],
            },
            KeyframeTrack {
                property: "transform.scale_x".into(),
                points: vec![point(0.0, start_scale), point(duration, end_scale)],
            },
            KeyframeTrack {
                property: "transform.scale_y".into(),
                points: vec![point(0.0, start_scale), point(duration, end_scale)],
            },
        ]);
        self.execute(Command::SetKeyframes {
            clip_id: selected,
            keyframes,
        });
        self.status = "pan/zoom animation applied".into();
    }

    fn start_motion_tracking(&mut self) {
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some(project) = self.project().cloned() else {
            return;
        };
        let Some((target_track, target_clip)) = project
            .find_clip(&selected)
            .map(|(track, clip)| (track.clone(), clip.clone()))
        else {
            return;
        };
        let Some(primary_track) = project.primary_video_track() else {
            self.status = "motion tracking requires a primary video track".into();
            return;
        };
        let target_is_primary = target_track.id == primary_track.id;
        let source_clip = if target_is_primary {
            target_clip.clone()
        } else {
            let Some(source) = primary_track.ordered_clips().into_iter().find(|clip| {
                clip.enabled && clip.timeline_start <= self.playhead && self.playhead < clip.end()
            }) else {
                self.status = "no primary video clip at playhead for tracking".into();
                return;
            };
            let mut analysis = source.clone();
            analysis.source_in +=
                (target_clip.timeline_start - source.timeline_start).max(0.0) * source.speed;
            analysis.duration = target_clip.duration;
            analysis
        };
        if source_clip.asset.media_type != AssetType::Video {
            self.status = "motion tracking source must be video".into();
            return;
        }
        if self.motion_track_tasks.contains_key(&selected) {
            self.status = "motion tracking already running".into();
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let clip_id = selected.clone();
        let canvas_width = project.canvas.width;
        let canvas_height = project.canvas.height;
        let frame_rate = project.frame_rate;
        let self_motion_center = self.motion_center;
        let base_x = target_clip.transform.x;
        let base_y = target_clip.transform.y;
        let base_scale = target_clip.transform.scale_x;
        let base_rotation = target_clip.transform.rotation_degrees;
        let invert = target_is_primary;
        let track_mask = self.motion_track_mask;
        if track_mask && target_clip.mask.is_none() {
            self.status = "selected clip has no mask to track".into();
            return;
        }
        std::thread::spawn(move || {
            let center = self_motion_center;
            let result = track_center_motion(
                &source_clip,
                frame_rate,
                canvas_width,
                canvas_height,
                center,
                base_x,
                base_y,
                base_scale,
                base_rotation,
                invert,
            )
            .map(|(tracks, confidence)| (clip_id, tracks, track_mask, false, confidence));
            let _ = sender.send(result);
        });
        self.motion_track_tasks.insert(selected, receiver);
        self.status = if target_is_primary {
            "motion stabilizing selected clip...".into()
        } else {
            "tracking primary video motion for selected overlay...".into()
        };
    }

    fn start_planar_tracking(&mut self) {
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some(project) = self.project().cloned() else {
            return;
        };
        let Some((target_track, target_clip)) = project
            .find_clip(&selected)
            .map(|(track, clip)| (track.clone(), clip.clone()))
        else {
            return;
        };
        let Some(primary_track) = project.primary_video_track() else {
            self.status = "planar tracking requires a primary video track".into();
            return;
        };
        let target_is_primary = target_track.id == primary_track.id;
        let source_clip = if target_is_primary {
            target_clip.clone()
        } else {
            let Some(source) = primary_track.ordered_clips().into_iter().find(|clip| {
                clip.enabled && clip.timeline_start <= self.playhead && self.playhead < clip.end()
            }) else {
                self.status = "no primary video clip at playhead for planar tracking".into();
                return;
            };
            let mut analysis = source.clone();
            analysis.source_in +=
                (target_clip.timeline_start - source.timeline_start).max(0.0) * source.speed;
            analysis.duration = target_clip.duration;
            analysis
        };
        if source_clip.asset.media_type != AssetType::Video {
            self.status = "planar tracking source must be video".into();
            return;
        }
        if self.motion_track_tasks.contains_key(&selected) {
            self.status = "motion tracking already running".into();
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let clip_id = selected.clone();
        let frame_rate = project.frame_rate;
        let center = self.motion_center;
        let planar_size = (self.planar_width, self.planar_height);
        std::thread::spawn(move || {
            let result = track_planar_motion(&source_clip, frame_rate, center, planar_size)
                .map(|(tracks, confidence)| (clip_id, tracks, false, true, confidence));
            let _ = sender.send(result);
        });
        self.motion_track_tasks.insert(selected, receiver);
        self.status = if target_is_primary {
            "planar tracking selected video...".into()
        } else {
            "planar tracking primary video for selected overlay...".into()
        };
    }

    fn start_face_blur_tracking(&mut self) {
        let Some(selected) = self.selected_clip.clone() else {
            self.status = "select a primary video clip for face blur".into();
            return;
        };
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let Some((source_track, source_clip)) = project
            .find_clip(&selected)
            .map(|(track, clip)| (track.clone(), clip.clone()))
        else {
            return;
        };
        let Some(primary_track) = project.primary_video_track() else {
            self.status = "face blur requires a primary video track".into();
            return;
        };
        if source_track.id != primary_track.id || source_clip.asset.media_type != AssetType::Video {
            self.status = "select the primary video clip to blur faces in".into();
            return;
        }
        let overlay_track = project
            .tracks
            .iter()
            .find(|track| {
                track.id != primary_track.id
                    && matches!(track.kind, TrackKind::Video | TrackKind::Sticker)
                    && !track.locked
            })
            .cloned();
        let mut commands = Vec::new();
        let track_id = if let Some(track) = &overlay_track {
            track.id.clone()
        } else {
            let track_id = unique_id("face-blur-track");
            commands.push(Command::AddTrack {
                track: Track {
                    id: track_id.clone(),
                    name: "Face blur".into(),
                    kind: TrackKind::Video,
                    muted: false,
                    visible: true,
                    solo: false,
                    locked: false,
                    volume: 1.0,
                    volume_keyframes: Vec::new(),
                    ducking: 0.0,
                    height: 42.0,
                    clips: Vec::new(),
                },
                index: None,
            });
            track_id
        };
        let mut blur_clip = source_clip.clone();
        blur_clip.id = unique_id("face-blur");
        blur_clip.name = "Tracked face blur".into();
        blur_clip.transition_out = None;
        blur_clip.volume = 0.0;
        blur_clip.mask = Some(Mask {
            kind: MaskKind::Ellipse,
            x: 0.5,
            y: 0.5,
            width: 0.16,
            height: 0.16,
            feather: 0.04,
            rotation_degrees: 0.0,
            points: Vec::new(),
            invert: false,
        });
        let mut pixelate = make_effect(EffectKind::Pixelate);
        pixelate.params = json!({"size": 18.0});
        blur_clip.effects.push(pixelate);
        let blur_clip_id = blur_clip.id.clone();
        commands.push(Command::AddClip {
            track_id,
            clip: blur_clip,
        });
        self.execute(Command::Batch { commands });
        self.selected_clip = Some(blur_clip_id);
        self.motion_track_mask = true;
        self.start_face_tracking();
    }

    fn start_face_tracking(&mut self) {
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some(project) = self.project().cloned() else {
            return;
        };
        let Some((target_track, target_clip)) = project
            .find_clip(&selected)
            .map(|(track, clip)| (track.clone(), clip.clone()))
        else {
            return;
        };
        let Some(primary_track) = project.primary_video_track() else {
            self.status = "face tracking requires a primary video track".into();
            return;
        };
        let target_is_primary = target_track.id == primary_track.id;
        let source_clip = if target_is_primary {
            target_clip.clone()
        } else {
            let Some(source) = primary_track.ordered_clips().into_iter().find(|clip| {
                clip.enabled && clip.timeline_start <= self.playhead && self.playhead < clip.end()
            }) else {
                self.status = "no primary video clip at playhead for face tracking".into();
                return;
            };
            let mut analysis = source.clone();
            analysis.source_in +=
                (target_clip.timeline_start - source.timeline_start).max(0.0) * source.speed;
            analysis.duration = target_clip.duration;
            analysis
        };
        if source_clip.asset.media_type != AssetType::Video {
            self.status = "face tracking source must be video".into();
            return;
        }
        if self.motion_track_tasks.contains_key(&selected) {
            self.status = "motion tracking already running".into();
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let clip_id = selected.clone();
        let canvas_width = project.canvas.width;
        let canvas_height = project.canvas.height;
        let frame_rate = project.frame_rate;
        let base_x = target_clip.transform.x;
        let base_y = target_clip.transform.y;
        let base_scale = target_clip.transform.scale_x;
        let base_rotation = target_clip.transform.rotation_degrees;
        let invert = target_is_primary;
        let track_mask = self.motion_track_mask;
        if track_mask && target_clip.mask.is_none() {
            self.status = "selected clip has no mask to face-track".into();
            return;
        }
        std::thread::spawn(move || {
            let result = track_face_motion(
                &source_clip,
                frame_rate,
                canvas_width,
                canvas_height,
                base_x,
                base_y,
                base_scale,
                base_rotation,
                invert,
            )
            .map(|(tracks, confidence)| (clip_id, tracks, track_mask, false, confidence));
            let _ = sender.send(result);
        });
        self.motion_track_tasks.insert(selected, receiver);
        self.status = if target_is_primary {
            "face-stabilizing selected video...".into()
        } else {
            "tracking primary-video face for selected overlay...".into()
        };
    }

    fn save_effect_template(&mut self) {
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some((_, clip)) = self
            .project()
            .and_then(|project| project.find_clip(&selected))
        else {
            return;
        };
        let name = sanitize_template_name(&self.effect_template_name);
        if name.is_empty() {
            self.status = "template name is empty".into();
            return;
        }
        let template = EffectTemplate {
            effects: clip.effects.clone(),
            keyframes: clip
                .keyframes
                .iter()
                .filter(|track| track.property.starts_with("effect."))
                .cloned()
                .collect(),
        };
        let directory = effect_template_directory();
        if let Err(error) = std::fs::create_dir_all(&directory) {
            self.status = format!("template directory failed: {error}");
            return;
        }
        let path = directory.join(format!("{name}.json"));
        match serde_json::to_string_pretty(&template)
            .map_err(|error| error.to_string())
            .and_then(|json| std::fs::write(&path, json).map_err(|error| error.to_string()))
        {
            Ok(()) => self.status = format!("effect template saved: {name}"),
            Err(error) => self.status = format!("effect template save failed: {error}"),
        }
    }

    fn apply_effect_template(&mut self) {
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some(clip) = self
            .project()
            .and_then(|project| project.find_clip(&selected))
            .map(|(_, clip)| clip.clone())
        else {
            return;
        };
        let name = sanitize_template_name(&self.effect_template_name);
        let path = effect_template_directory().join(format!("{name}.json"));
        let template = std::fs::read_to_string(&path)
            .ok()
            .and_then(|json| serde_json::from_str::<EffectTemplate>(&json).ok());
        let Some(template) = template else {
            self.status = format!("effect template not found: {name}");
            return;
        };
        let mut keyframes = clip
            .keyframes
            .iter()
            .filter(|track| !track.property.starts_with("effect."))
            .cloned()
            .collect::<Vec<_>>();
        keyframes.extend(template.keyframes);
        self.execute(Command::Batch {
            commands: vec![
                Command::SetEffects {
                    clip_id: selected.clone(),
                    effects: template
                        .effects
                        .into_iter()
                        .map(|mut effect| {
                            effect.id = unique_id("effect");
                            effect
                        })
                        .collect(),
                },
                Command::SetKeyframes {
                    clip_id: selected,
                    keyframes,
                },
            ],
        });
        self.status = format!("effect template applied: {name}");
    }

    fn synchronize_audio_selected(&mut self) {
        let Some(target_id) = self.selected_clip.clone() else {
            return;
        };
        if self.audio_sync_task.is_some() {
            self.status = "audio synchronization is already running".into();
            return;
        }
        let Some(project) = self.project().cloned() else {
            return;
        };
        let Some((_, target)) = project.find_clip(&target_id) else {
            return;
        };
        let Some(reference_id) = self
            .selected_clips
            .iter()
            .find(|candidate| candidate.as_str() != target_id)
            .cloned()
        else {
            self.status = "select the target clip plus one reference clip for audio sync".into();
            return;
        };
        let Some((_, reference)) = project.find_clip(&reference_id) else {
            return;
        };
        if !matches!(target.asset.media_type, AssetType::Video | AssetType::Audio)
            || !matches!(
                reference.asset.media_type,
                AssetType::Video | AssetType::Audio
            )
        {
            self.status = "audio sync requires audio-bearing video/audio clips".into();
            return;
        }
        if target.reverse || reference.reverse {
            self.status = "audio sync requires forward playback clips".into();
            return;
        }
        let target_path = target.asset.path.clone();
        let reference_path = reference.asset.path.clone();
        let target_start = target.source_in;
        let reference_start = reference.source_in;
        let duration = target
            .source_duration()
            .min(reference.source_duration())
            .clamp(1.0, 30.0);
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = estimate_audio_delay(
                &reference_path,
                reference_start,
                &target_path,
                target_start,
                duration,
            )
            .map(|delay| (target_id, delay));
            let _ = sender.send(result);
        });
        self.audio_sync_task = Some(receiver);
        self.status = "synchronizing audio waveforms in background...".into();
    }

    fn cut_silence_selected(&mut self) {
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        if self.silence_task.is_some() {
            self.status = "silence analysis is already running".into();
            return;
        }
        let Some(project) = self.project().cloned() else {
            return;
        };
        let Some((_, clip)) = project.find_clip(&selected) else {
            return;
        };
        if !matches!(clip.asset.media_type, AssetType::Video | AssetType::Audio) {
            self.status = "select a video or audio clip to cut silence".into();
            return;
        }
        if clip.reverse || clip.keyframes.iter().any(|track| track.property == "speed") {
            self.status = "silence cutting currently requires forward constant-speed media".into();
            return;
        }
        let source_duration = clip.source_out() - clip.source_in;
        if source_duration <= 0.2 {
            self.status = "clip is too short for silence cutting".into();
            return;
        }
        let path = clip.asset.path.clone();
        let source_in = clip.source_in;
        let source_out = clip.source_out();
        let threshold = self.silence_threshold_db;
        let minimum = self.silence_min_duration.max(0.05);
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = detect_silence_intervals(&path, source_in, source_out, threshold, minimum)
                .map(|silences| (selected, silences));
            let _ = sender.send(result);
        });
        self.silence_task = Some(receiver);
        self.status = "analyzing silence in background...".into();
    }

    fn apply_silence_cut(&mut self, selected: String, silences: Vec<(f64, f64)>) {
        let Some(project) = self.project().cloned() else {
            return;
        };
        let Some((track, clip)) = project.find_clip(&selected) else {
            self.status = "selected clip changed before silence cutting finished".into();
            return;
        };
        if silences.is_empty() {
            self.status = "no silence detected with the current threshold/duration".into();
            return;
        }
        let source_duration = clip.source_out() - clip.source_in;
        let speed = clip.speed.max(0.000_001);
        let mut audible = Vec::new();
        let mut cursor = 0.0f64;
        for (start, end) in silences {
            let start = start.clamp(0.0, source_duration);
            let end = end.clamp(0.0, source_duration);
            if start > cursor + 0.08 {
                audible.push((cursor, start));
            }
            cursor = cursor.max(end);
        }
        if cursor < source_duration - 0.08 {
            audible.push((cursor, source_duration));
        }
        if audible.is_empty() {
            self.status = "the whole clip is silent".into();
            return;
        }
        let mut commands = vec![Command::RemoveClip {
            clip_id: selected.clone(),
        }];
        let mut timeline_cursor = clip.timeline_start;
        for (index, (start, end)) in audible.iter().enumerate() {
            let mut segment = clip.clone();
            segment.id = unique_id(&format!("silence-cut-{index}"));
            segment.name = format!("{} · {}", clip.name, index + 1);
            segment.timeline_start = timeline_cursor;
            segment.duration = (end - start) / speed;
            segment.source_in = clip.source_in + start;
            segment.keyframes =
                slice_constant_speed_keyframes(&clip.keyframes, *start, *end, speed);
            segment.transition_out = None;
            timeline_cursor += segment.duration;
            commands.push(Command::AddClip {
                track_id: track.id.clone(),
                clip: segment,
            });
        }
        let removed_duration = (clip.duration
            - audible
                .iter()
                .map(|(start, end)| (end - start) / speed)
                .sum::<f64>())
        .max(0.0);
        if removed_duration > 0.000_001 {
            commands.push(Command::RippleShiftAfter {
                at: clip.end(),
                delta: -removed_duration,
            });
        }
        self.execute(Command::Batch { commands });
        self.selected_clip = None;
        self.selected_clips.clear();
        self.status = format!(
            "removed silence into {} concise segments and rippled {:.2}s",
            audible.len(),
            removed_duration
        );
    }

    fn auto_white_balance_selected(&mut self) {
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some(project) = self.project().cloned() else {
            return;
        };
        let Some((_, clip)) = project.find_clip(&selected) else {
            return;
        };
        if !matches!(clip.asset.media_type, AssetType::Video | AssetType::Image) {
            self.status = "select a video or image clip for auto color".into();
            return;
        }
        let source_time = if clip.asset.media_type == AssetType::Video {
            let elapsed = (self.playhead - clip.timeline_start).max(0.0) * clip.speed;
            if clip.reverse {
                clip.source_out() - elapsed
            } else {
                clip.source_in + elapsed
            }
        } else {
            0.0
        };
        match analyze_white_balance(
            &clip.asset.path,
            source_time,
            clip.asset.media_type == AssetType::Video,
        ) {
            Ok((red, green, blue)) => {
                let mut effects = clip.effects.clone();
                effects.retain(|effect| {
                    !matches!(
                        &effect.kind,
                        EffectKind::Custom(filter)
                            if filter.starts_with("colorchannelmixer=rr=")
                    )
                });
                effects.push(Effect {
                    id: unique_id("auto-color"),
                    kind: EffectKind::Custom(format!(
                        "colorchannelmixer=rr={red:.4}:gg={green:.4}:bb={blue:.4}"
                    )),
                    enabled: true,
                    params: json!({}),
                });
                self.execute(Command::SetEffects {
                    clip_id: selected,
                    effects,
                });
                self.status =
                    format!("auto white balance applied ({red:.2}, {green:.2}, {blue:.2})");
            }
            Err(error) => self.status = format!("auto color analysis failed: {error}"),
        }
    }

    fn normalize_selected_audio(&mut self) {
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some(project) = self.project().cloned() else {
            return;
        };
        let Some((_, clip)) = project.find_clip(&selected) else {
            return;
        };
        if !matches!(clip.asset.media_type, AssetType::Audio | AssetType::Video) {
            self.status = "select an audio or video clip to normalize".into();
            return;
        }
        self.status = "measuring loudness...".into();
        match measure_integrated_loudness(&clip.asset.path) {
            Ok(loudness) => {
                let gain_db = -14.0 - loudness;
                let volume = (clip.volume * 10_f64.powf(gain_db / 20.0)).clamp(0.0, 10.0);
                self.execute(Command::SetVolume {
                    clip_id: selected,
                    volume,
                });
                self.status = format!("normalized {loudness:.1} LUFS toward -14 LUFS");
            }
            Err(error) => self.status = format!("loudness measurement failed: {error}"),
        }
    }

    fn detach_selected_audio(&mut self) {
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some(project) = self.project().cloned() else {
            return;
        };
        let Some((_, clip)) = project.find_clip(&selected) else {
            return;
        };
        if clip.asset.media_type != AssetType::Video {
            self.status = "select a video clip to detach audio".into();
            return;
        }
        let mut commands = Vec::new();
        let track_id = if let Some(track) = project
            .tracks
            .iter()
            .find(|track| track.kind == TrackKind::Audio && !track.locked)
        {
            track.id.clone()
        } else {
            let track_id = unique_id("detached-audio-track");
            commands.push(Command::AddTrack {
                track: Track {
                    id: track_id.clone(),
                    name: "Detached audio".into(),
                    kind: TrackKind::Audio,
                    muted: false,
                    visible: true,
                    solo: false,
                    locked: false,
                    volume: 1.0,
                    volume_keyframes: Vec::new(),
                    ducking: 0.0,
                    height: 42.0,
                    clips: Vec::new(),
                },
                index: None,
            });
            track_id
        };
        let mut audio_clip = clip.clone();
        audio_clip.id = unique_id("detached-audio");
        audio_clip.name = format!("{} audio", clip.name);
        audio_clip.transform = Transform::default();
        audio_clip.crop = Crop::default();
        audio_clip.mask = None;
        audio_clip.transition_out = None;
        commands.push(Command::AddClip {
            track_id,
            clip: audio_clip,
        });
        commands.push(Command::SetVolume {
            clip_id: selected,
            volume: 0.0,
        });
        self.execute(Command::Batch { commands });
        self.status = "audio detached to audio track".into();
    }

    fn freeze_selected_frame(&mut self) {
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some(project) = self.project().cloned() else {
            return;
        };
        let Some((_, clip)) = project.find_clip(&selected) else {
            return;
        };
        if clip.asset.media_type != AssetType::Video
            || self.playhead <= clip.timeline_start
            || self.playhead >= clip.end()
        {
            self.status = "place the playhead inside a video clip to freeze".into();
            return;
        }
        let elapsed = (self.playhead - clip.timeline_start) * clip.speed;
        let source_time = if clip.reverse {
            clip.source_out() - elapsed
        } else {
            clip.source_in + elapsed
        };
        let output = PathBuf::from(&clip.asset.path)
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join(format!(
                ".rustcut-freeze-{}-{}.png",
                clip.id,
                (self.playhead * 1000.0).round() as u64
            ));
        let result = ProcessCommand::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-ss",
                &format!("{source_time:.3}"),
                "-i",
                &clip.asset.path,
                "-frames:v",
                "1",
                output.to_string_lossy().as_ref(),
            ])
            .output();
        match result {
            Ok(process) if process.status.success() && output.exists() => {
                let unique = unique_id("freeze");
                self.execute(Command::InsertFreezeFrame {
                    clip_id: selected.clone(),
                    at: self.playhead,
                    duration: 2.0,
                    image_path: output.to_string_lossy().into_owned(),
                    freeze_id: unique.clone(),
                    left_id: format!("{unique}-left"),
                    right_id: format!("{unique}-right"),
                });
                self.selected_clip = Some(unique);
                self.status = "freeze frame inserted".into();
            }
            Ok(process) => {
                self.status = format!(
                    "freeze extraction failed: {}",
                    String::from_utf8_lossy(&process.stderr).trim()
                );
            }
            Err(error) => self.status = format!("freeze extraction failed: {error}"),
        }
    }

    fn copy_selected(&mut self) {
        let Some(project) = self.project().cloned() else {
            return;
        };
        let ids = if self.selected_clips.is_empty() {
            self.selected_clip.clone().into_iter().collect::<Vec<_>>()
        } else {
            self.selected_clips.clone()
        };
        let mut copied = Vec::new();
        for id in ids {
            if let Some((track, clip)) = project.find_clip(&id) {
                copied.push((clip.clone(), track.id.clone(), clip.timeline_start));
            }
        }
        copied.sort_by(|left, right| left.2.total_cmp(&right.2));
        if copied.is_empty() {
            self.status = "nothing selected to copy".into();
            return;
        }
        self.clipboard = copied
            .into_iter()
            .map(|(clip, track_id, _)| (clip, track_id))
            .collect();
        self.status = format!("copied {} clip(s)", self.clipboard.len());
    }

    fn paste_clip(&mut self) {
        if self.clipboard.is_empty() {
            self.status = "clipboard is empty".into();
            return;
        }
        let Some(project) = self.project().cloned() else {
            return;
        };
        let first_start = self
            .clipboard
            .iter()
            .map(|(clip, _)| clip.timeline_start)
            .fold(f64::INFINITY, f64::min);
        let clipboard_span = self
            .clipboard
            .iter()
            .map(|(clip, _)| clip.end() - first_start)
            .fold(0.0, f64::max);
        let mut commands = Vec::new();
        if self.paste_insert_mode && clipboard_span > 0.0 {
            commands.push(Command::RippleInsertTime {
                at: self.playhead,
                duration: clipboard_span,
            });
        }
        let mut pasted_ids = Vec::new();
        let mut used_transition_ids: std::collections::HashSet<String> = project
            .tracks
            .iter()
            .flat_map(|track| &track.clips)
            .filter_map(|clip| clip.transition_out.as_ref())
            .map(|transition| transition.id.clone())
            .collect();
        for (template, source_track_id) in &self.clipboard {
            let Some(source_track) = project
                .tracks
                .iter()
                .find(|track| track.id == *source_track_id)
            else {
                continue;
            };
            let target_track = project
                .tracks
                .iter()
                .find(|track| track.id == *source_track_id && !track.locked)
                .or_else(|| {
                    project
                        .tracks
                        .iter()
                        .find(|track| track.kind == source_track.kind && !track.locked)
                });
            let Some(target_track) = target_track else {
                continue;
            };
            let mut clip = template.clone();
            clip.id = unique_id("paste");
            if let Some(transition) = &mut clip.transition_out {
                let base = transition.id.clone();
                let mut candidate = format!("{base}-copy");
                let mut counter = 2;
                while used_transition_ids.contains(&candidate) {
                    candidate = format!("{base}-copy-{counter}");
                    counter += 1;
                }
                used_transition_ids.insert(candidate.clone());
                transition.id = candidate;
            }
            let desired = self.playhead + (template.timeline_start - first_start);
            clip.timeline_start = if self.paste_insert_mode {
                desired.max(0.0)
            } else {
                find_free_start(target_track, desired.max(0.0), clip.duration)
            };
            let clip_end = clip.end();
            let has_adjacent_follower = target_track
                .clips
                .iter()
                .any(|existing| (existing.timeline_start - clip_end).abs() < 0.000_001);
            if !has_adjacent_follower {
                clip.transition_out = None;
            }
            pasted_ids.push(clip.id.clone());
            commands.push(Command::AddClip {
                track_id: target_track.id.clone(),
                clip,
            });
        }
        if commands.is_empty() {
            self.status = "no unlocked target track for paste".into();
            return;
        }
        self.execute(Command::Batch { commands });
        self.selected_clip = pasted_ids.first().cloned();
        self.selected_clips = pasted_ids.clone();
        self.status = format!("pasted {} clip(s)", pasted_ids.len());
    }

    fn delete_selected(&mut self) {
        let ids = if self.selected_clips.is_empty() {
            self.selected_clip.clone().into_iter().collect::<Vec<_>>()
        } else {
            self.selected_clips.clone()
        };
        if ids.is_empty() {
            return;
        }
        self.execute(Command::Batch {
            commands: ids
                .iter()
                .cloned()
                .map(|clip_id| Command::RemoveClip { clip_id })
                .collect(),
        });
        self.selected_clip = None;
        self.selected_clips.clear();
    }

    fn add_empty_track(&mut self, kind: TrackKind) {
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let kind_name = format!("{kind:?}").to_lowercase();
        let track_id = unique_id(&format!("{kind_name}-track"));
        self.execute(Command::AddTrack {
            track: Track {
                id: track_id,
                name: format!("{} {}", kind_name, project.tracks.len() + 1),
                kind,
                muted: false,
                visible: true,
                solo: false,
                locked: false,
                volume: 1.0,
                volume_keyframes: Vec::new(),
                ducking: 0.0,
                height: 42.0,
                clips: Vec::new(),
            },
            index: None,
        });
    }

    fn export_captions(&mut self) {
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let mut captions: Vec<Caption> = project
            .tracks
            .iter()
            .filter(|track| track.kind == TrackKind::Text)
            .flat_map(|track| track.clips.iter())
            .filter_map(|clip| {
                clip.text_content.as_ref().map(|text| Caption {
                    start: clip.timeline_start,
                    end: clip.end(),
                    text: text.clone(),
                })
            })
            .collect();
        captions.sort_by(|left, right| left.start.total_cmp(&right.start));
        if captions.is_empty() {
            self.status = "no text captions to export".into();
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .add_filter("captions", &["srt", "vtt"])
            .set_file_name("captions.srt")
            .save_file()
        else {
            return;
        };
        let contents = if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("vtt"))
        {
            write_vtt(&captions)
        } else {
            write_srt(&captions)
        };
        match std::fs::write(&path, contents) {
            Ok(()) => self.status = format!("exported {} captions", captions.len()),
            Err(error) => self.status = format!("caption export failed: {error}"),
        }
    }

    fn add_caption_clips(&mut self, captions: Vec<Caption>) {
        if captions.is_empty() {
            self.status = "no captions found".into();
            return;
        }
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let caption_count = captions.len();
        let mut commands = Vec::new();
        let track_id = if let Some(track) = project
            .tracks
            .iter()
            .find(|track| track.kind == TrackKind::Text && !track.locked)
        {
            track.id.clone()
        } else {
            let track_id = unique_id("caption-track");
            commands.push(Command::AddTrack {
                track: Track {
                    id: track_id.clone(),
                    name: "Captions".into(),
                    kind: TrackKind::Text,
                    muted: false,
                    visible: true,
                    solo: false,
                    locked: false,
                    volume: 1.0,
                    volume_keyframes: Vec::new(),
                    ducking: 0.0,
                    height: 42.0,
                    clips: Vec::new(),
                },
                index: None,
            });
            track_id
        };
        for (index, caption) in captions.iter().enumerate() {
            let id = unique_id(&format!("caption-{index}"));
            commands.push(Command::AddClip {
                track_id: track_id.clone(),
                clip: Clip {
                    id: id.clone(),
                    name: format!("Caption {}", index + 1),
                    enabled: true,
                    color: Some("yellow".into()),
                    asset: AssetRef {
                        path: String::new(),
                        proxy_path: None,
                        media_type: AssetType::Text,
                    },
                    text_content: Some(caption.text.clone()),
                    text_style: Some(Default::default()),
                    timeline_start: caption.start,
                    duration: caption.end - caption.start,
                    source_in: 0.0,
                    speed: 1.0,
                    maintain_pitch: true,
                    reverse: false,
                    loop_source: false,
                    freeze_frame: None,
                    optical_flow: false,
                    fit_mode: rustcut::model::FitMode::Fit,
                    crop: Crop::default(),
                    mask: None,
                    transition_out: None,
                    blend_mode: BlendMode::Normal,
                    transform: Transform {
                        y: 145.0,
                        ..Transform::default()
                    },
                    opacity: 1.0,
                    volume: 0.0,
                    pan: 0.0,
                    effects: Vec::new(),
                    keyframes: Vec::new(),
                    group_id: None,
                },
            });
        }
        self.execute(Command::Batch { commands });
        self.status = format!("imported {caption_count} captions");
    }

    fn start_auto_captions(&mut self) {
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        if self.caption_task.is_some() {
            self.status = "auto captions already running".into();
            return;
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = transcribe_project_captions(&project);
            let _ = sender.send(result);
        });
        self.caption_task = Some(receiver);
        self.status = "auto captions transcribing project audio...".into();
    }

    fn start_text_to_speech(&mut self) {
        let Some(selected) = self.selected_clip.clone() else {
            self.status = "select a text clip for speech synthesis".into();
            return;
        };
        let Some(clip) = self
            .project()
            .and_then(|project| project.find_clip(&selected))
            .map(|(_, clip)| clip.clone())
        else {
            return;
        };
        if clip.asset.media_type != AssetType::Text {
            self.status = "select a text clip for speech synthesis".into();
            return;
        }
        let Some(text) = clip
            .text_content
            .clone()
            .filter(|text| !text.trim().is_empty())
        else {
            self.status = "text clip is empty".into();
            return;
        };
        if self.tts_task.is_some() {
            self.status = "speech synthesis already running".into();
            return;
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = synthesize_text_to_speech(&text);
            let _ = sender.send(result);
        });
        self.tts_task = Some(receiver);
        self.status = "synthesizing speech locally...".into();
    }

    fn import_captions(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("captions", &["srt", "vtt"])
            .pick_file()
        else {
            return;
        };
        let captions = match std::fs::read_to_string(&path) {
            Ok(contents) => {
                if path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("vtt"))
                {
                    parse_vtt(&contents)
                } else {
                    parse_srt(&contents)
                }
            }
            Err(error) => {
                self.status = format!("caption import failed: {error}");
                return;
            }
        };
        self.add_caption_clips(captions);
    }

    fn add_text_clip(&mut self) {
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let mut commands = Vec::new();
        let (track_id, existing_track) = if let Some(track) = project
            .tracks
            .iter()
            .find(|track| track.kind == TrackKind::Text && !track.locked)
        {
            (track.id.clone(), Some(track.clone()))
        } else {
            let track_id = format!("text-track-{}", project.tracks.len() + 1);
            commands.push(Command::AddTrack {
                track: Track {
                    id: track_id.clone(),
                    name: "Text".into(),
                    kind: TrackKind::Text,
                    muted: false,
                    visible: true,
                    solo: false,
                    locked: false,
                    volume: 1.0,
                    volume_keyframes: Vec::new(),
                    ducking: 0.0,
                    height: 42.0,
                    clips: Vec::new(),
                },
                index: None,
            });
            (track_id, None)
        };
        let duration = 2.0;
        let start = existing_track
            .as_ref()
            .map(|track| find_free_start(track, self.playhead, duration))
            .unwrap_or(self.playhead);
        let id = unique_id("text");
        let transform = Transform {
            y: 120.0,
            ..Transform::default()
        };
        let clip = Clip {
            id: id.clone(),
            name: "New text".into(),
            enabled: true,
            color: None,
            asset: AssetRef {
                path: String::new(),
                proxy_path: None,
                media_type: AssetType::Text,
            },
            text_content: Some("New text".into()),
            text_style: Some(Default::default()),
            timeline_start: start,
            duration,
            source_in: 0.0,
            speed: 1.0,
            maintain_pitch: true,
            reverse: false,
            loop_source: false,
            freeze_frame: None,
            optical_flow: false,
            fit_mode: rustcut::model::FitMode::Fit,
            crop: Crop::default(),
            mask: None,
            transition_out: None,
            blend_mode: BlendMode::Normal,
            transform,
            opacity: 1.0,
            volume: 1.0,
            pan: 0.0,
            effects: Vec::new(),
            keyframes: Vec::new(),
            group_id: None,
        };
        commands.push(Command::AddClip { track_id, clip });
        self.execute(Command::Batch { commands });
        self.selected_clip = Some(id);
    }

    fn add_shape_clip(&mut self, shape: &str) {
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let cache_dir = cache_directory("generated-shapes");
        let _ = std::fs::create_dir_all(&cache_dir);
        let asset_path = cache_dir.join(format!("{shape}.png"));
        if !asset_path.exists() {
            let source = if shape == "circle" {
                "color=c=black@0:s=512x512,format=rgba,geq=r=255:g=255:b=255:a='if(lte((X-W/2)^2+(Y-H/2)^2,(H/2)^2),255,0)'"
            } else {
                "color=c=white:s=512x512"
            };
            let output = ProcessCommand::new("ffmpeg")
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    source,
                    "-frames:v",
                    "1",
                ])
                .arg(&asset_path)
                .output();
            if !matches!(output, Ok(process) if process.status.success()) {
                self.status = "shape generation failed".into();
                return;
            }
        }
        let mut commands = Vec::new();
        let (track_id, existing_track) = if let Some(track) = project
            .tracks
            .iter()
            .find(|track| track.kind == TrackKind::Sticker && !track.locked)
        {
            (track.id.clone(), Some(track.clone()))
        } else {
            let track_id = format!("sticker-track-{}", project.tracks.len() + 1);
            commands.push(Command::AddTrack {
                track: Track {
                    id: track_id.clone(),
                    name: "Stickers".into(),
                    kind: TrackKind::Sticker,
                    muted: false,
                    visible: true,
                    solo: false,
                    locked: false,
                    volume: 1.0,
                    volume_keyframes: Vec::new(),
                    ducking: 0.0,
                    height: 42.0,
                    clips: Vec::new(),
                },
                index: None,
            });
            (track_id, None)
        };
        let duration = 3.0;
        let start = existing_track
            .as_ref()
            .map(|track| find_free_start(track, self.playhead, duration))
            .unwrap_or(self.playhead);
        let id = unique_id(shape);
        let clip = Clip {
            id: id.clone(),
            name: format!("{shape} sticker"),
            enabled: true,
            color: None,
            asset: AssetRef {
                path: asset_path.to_string_lossy().into_owned(),
                proxy_path: None,
                media_type: AssetType::Image,
            },
            text_content: None,
            text_style: None,
            timeline_start: start,
            duration,
            source_in: 0.0,
            speed: 1.0,
            maintain_pitch: true,
            reverse: false,
            loop_source: false,
            freeze_frame: None,
            optical_flow: false,
            fit_mode: rustcut::model::FitMode::Fit,
            crop: Crop::default(),
            mask: None,
            transition_out: None,
            blend_mode: BlendMode::Normal,
            transform: Transform {
                scale_x: 0.35,
                scale_y: 0.35,
                ..Transform::default()
            },
            opacity: 1.0,
            volume: 0.0,
            pan: 0.0,
            effects: Vec::new(),
            keyframes: Vec::new(),
            group_id: None,
        };
        commands.push(Command::AddClip { track_id, clip });
        self.execute(Command::Batch { commands });
        self.selected_clip = Some(id);
        self.status = format!("{shape} sticker added");
    }

    fn add_adjustment_clip(&mut self) {
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let mut commands = Vec::new();
        let (track_id, existing_track) = if let Some(track) = project
            .tracks
            .iter()
            .find(|track| track.kind == TrackKind::Adjustment && !track.locked)
        {
            (track.id.clone(), Some(track.clone()))
        } else {
            let track_id = format!("adjustment-track-{}", project.tracks.len() + 1);
            commands.push(Command::AddTrack {
                track: Track {
                    id: track_id.clone(),
                    name: "Adjustment".into(),
                    kind: TrackKind::Adjustment,
                    muted: false,
                    visible: true,
                    solo: false,
                    locked: false,
                    volume: 1.0,
                    volume_keyframes: Vec::new(),
                    ducking: 0.0,
                    height: 42.0,
                    clips: Vec::new(),
                },
                index: None,
            });
            (track_id, None)
        };
        let duration = 2.0;
        let start = existing_track
            .as_ref()
            .map(|track| find_free_start(track, self.playhead, duration))
            .unwrap_or(self.playhead);
        let id = unique_id("adjustment");
        let clip = Clip {
            id: id.clone(),
            name: "Adjustment".into(),
            enabled: true,
            color: None,
            asset: AssetRef {
                path: String::new(),
                proxy_path: None,
                media_type: AssetType::Generated,
            },
            text_content: None,
            text_style: None,
            timeline_start: start,
            duration,
            source_in: 0.0,
            speed: 1.0,
            maintain_pitch: true,
            reverse: false,
            loop_source: false,
            freeze_frame: None,
            optical_flow: false,
            fit_mode: rustcut::model::FitMode::Fit,
            crop: Crop::default(),
            mask: None,
            transition_out: None,
            blend_mode: BlendMode::Normal,
            transform: Transform::default(),
            opacity: 1.0,
            volume: 0.0,
            pan: 0.0,
            effects: Vec::new(),
            keyframes: Vec::new(),
            group_id: None,
        };
        commands.push(Command::AddClip { track_id, clip });
        self.execute(Command::Batch { commands });
        self.selected_clip = Some(id);
    }

    fn add_text_template(&mut self, template: &str) {
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let mut commands = Vec::new();
        let (track_id, existing_track) = if let Some(track) = project
            .tracks
            .iter()
            .find(|track| track.kind == TrackKind::Text && !track.locked)
        {
            (track.id.clone(), Some(track.clone()))
        } else {
            let track_id = format!("text-track-{}", project.tracks.len() + 1);
            commands.push(Command::AddTrack {
                track: Track {
                    id: track_id.clone(),
                    name: "Text".into(),
                    kind: TrackKind::Text,
                    muted: false,
                    visible: true,
                    solo: false,
                    locked: false,
                    volume: 1.0,
                    volume_keyframes: Vec::new(),
                    ducking: 0.0,
                    height: 42.0,
                    clips: Vec::new(),
                },
                index: None,
            });
            (track_id, None)
        };
        let (name, content, y, style, duration) = match template {
            "title" => (
                "Title",
                "TITLE TEXT",
                0.0,
                TextStyle {
                    font_size: 82.0,
                    border_width: 4.0,
                    shadow_y: 4.0,
                    ..TextStyle::default()
                },
                3.0,
            ),
            "lower-third" => (
                "Lower third",
                "NAME | TITLE",
                210.0,
                TextStyle {
                    font_size: 42.0,
                    align: TextAlign::Left,
                    background_color: "black@0.55".into(),
                    box_padding: 12.0,
                    border_width: 0.0,
                    ..TextStyle::default()
                },
                4.0,
            ),
            _ => (
                "Caption",
                "Caption text",
                155.0,
                TextStyle {
                    font_size: 44.0,
                    background_color: "black@0.45".into(),
                    box_padding: 8.0,
                    border_width: 1.0,
                    ..TextStyle::default()
                },
                2.5,
            ),
        };
        let start = existing_track
            .as_ref()
            .map(|track| find_free_start(track, self.playhead, duration))
            .unwrap_or(self.playhead);
        let id = unique_id(template);
        let clip = Clip {
            id: id.clone(),
            name: name.into(),
            enabled: true,
            color: None,
            asset: AssetRef {
                path: String::new(),
                proxy_path: None,
                media_type: AssetType::Text,
            },
            text_content: Some(content.into()),
            text_style: Some(style),
            timeline_start: start,
            duration,
            source_in: 0.0,
            speed: 1.0,
            maintain_pitch: true,
            reverse: false,
            loop_source: false,
            freeze_frame: None,
            optical_flow: false,
            fit_mode: rustcut::model::FitMode::Fit,
            crop: Crop::default(),
            mask: None,
            transition_out: None,
            blend_mode: BlendMode::Normal,
            transform: Transform {
                y,
                ..Transform::default()
            },
            opacity: 1.0,
            volume: 0.0,
            pan: 0.0,
            effects: Vec::new(),
            keyframes: Vec::new(),
            group_id: None,
        };
        commands.push(Command::AddClip { track_id, clip });
        self.execute(Command::Batch { commands });
        self.selected_clip = Some(id);
        self.status = format!("{name} template added");
    }

    fn insert_social_hook_template(&mut self) {
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let track_id = unique_id("social-template-track");
        let mut commands = vec![Command::AddTrack {
            track: Track {
                id: track_id.clone(),
                name: "Social template".into(),
                kind: TrackKind::Text,
                muted: false,
                visible: true,
                solo: false,
                locked: false,
                volume: 1.0,
                volume_keyframes: Vec::new(),
                ducking: 0.0,
                height: 42.0,
                clips: Vec::new(),
            },
            index: None,
        }];
        let start = self.playhead.max(0.0);
        let canvas_scale = (project.canvas.height as f64 / 720.0).clamp(0.5, 2.5);
        let parts = [
            ("HOOK", "STOP SCROLLING", 1.25, 86.0, -80.0, "#ffe84d"),
            (
                "VALUE",
                "3 things you need to know",
                1.45,
                52.0,
                0.0,
                "white",
            ),
            ("CTA", "FOLLOW FOR PART 2", 1.3, 58.0, 115.0, "#7cffb2"),
        ];
        let mut cursor = start;
        let mut first_id = None;
        for (name, content, duration, font_size, y, color) in parts {
            let id = unique_id("social-template");
            if first_id.is_none() {
                first_id = Some(id.clone());
            }
            let mut clip = template_text_clip(
                &id,
                name,
                content,
                cursor,
                duration,
                y,
                TextStyle {
                    font_size: font_size * canvas_scale,
                    color: color.into(),
                    border_width: 4.0,
                    shadow_y: 4.0,
                    background_color: "black@0.25".into(),
                    box_padding: 10.0,
                    ..TextStyle::default()
                },
            );
            clip.keyframes = vec![keyframe_track(
                "opacity",
                vec![
                    (0.0, 0.0),
                    (0.14, 1.0),
                    ((duration - 0.16).max(0.15), 1.0),
                    (duration, 0.0),
                ],
            )];
            commands.push(Command::AddClip {
                track_id: track_id.clone(),
                clip,
            });
            cursor += duration;
        }
        self.execute(Command::Batch { commands });
        self.selected_clip = first_id;
        self.status = "social hook template inserted".into();
    }

    fn import_media_clip(&mut self) {
        let path = self.import_path.trim().to_owned();
        if path.is_empty() {
            self.status = "enter a media path to import".into();
            return;
        }
        self.insert_media_asset(path);
    }

    fn ripple_insert_media_asset(&mut self, path: String) {
        let is_image = PathBuf::from(&path)
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|extension| {
                matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"
                )
            });
        let duration = if is_image {
            3.0
        } else {
            match probe_media(&path) {
                Ok(info) => info.duration.max(0.1),
                Err(error) => {
                    self.status = format!("media probe failed: {error}");
                    return;
                }
            }
        };
        self.execute(Command::RippleInsertTime {
            at: self.playhead,
            duration,
        });
        self.insert_media_asset(path);
    }

    fn overwrite_media_asset(&mut self, path: String) {
        let is_image = PathBuf::from(&path)
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|extension| {
                matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"
                )
            });
        let duration = if is_image {
            3.0
        } else {
            match probe_media(&path) {
                Ok(info) => info.duration.max(0.1),
                Err(error) => {
                    self.status = format!("media probe failed: {error}");
                    return;
                }
            }
        };
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let media_type = if is_image {
            AssetType::Image
        } else {
            match probe_media(&path) {
                Ok(info) if info.has_video() => AssetType::Video,
                Ok(info) if info.has_audio() => AssetType::Audio,
                _ => {
                    self.status = "media has neither video nor audio".into();
                    return;
                }
            }
        };
        let desired_kind = if media_type == AssetType::Audio {
            TrackKind::Audio
        } else {
            TrackKind::Video
        };
        let primary_track_id = project.primary_video_track().map(|track| track.id.as_str());
        let Some(track) = project.tracks.iter().find(|track| {
            track.kind == desired_kind
                && !track.locked
                && (desired_kind == TrackKind::Audio
                    || primary_track_id.is_none()
                    || Some(track.id.as_str()) != primary_track_id)
        }) else {
            self.status = "no editable target track for overwrite".into();
            return;
        };
        self.execute(Command::OverwriteRange {
            track_id: track.id.clone(),
            start: self.playhead,
            end: self.playhead + duration,
        });
        self.insert_media_asset(path);
    }

    fn insert_media_asset(&mut self, path: String) {
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let info = match probe_media(&path) {
            Ok(info) => info,
            Err(error) => {
                self.status = format!("media probe failed: {error}");
                return;
            }
        };
        self.media_info_cache.insert(path.clone(), info.clone());
        let is_image = PathBuf::from(&path)
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|extension| {
                matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"
                )
            });
        let media_type = if is_image {
            AssetType::Image
        } else if info.has_video() {
            AssetType::Video
        } else if info.has_audio() {
            AssetType::Audio
        } else {
            self.status = "media has neither video nor audio".into();
            return;
        };
        if self.auto_proxy
            && media_type == AssetType::Video
            && info.width.is_some_and(|width| width > 640)
            && !self.proxy_tasks.contains_key(&path)
        {
            self.start_proxy_generation(path.clone());
        }
        let duration = if is_image {
            3.0
        } else {
            info.duration.max(0.1)
        };
        let desired_kind = if media_type == AssetType::Audio {
            TrackKind::Audio
        } else {
            TrackKind::Video
        };
        let primary_track_id = project.primary_video_track().map(|track| track.id.as_str());
        let existing = project.tracks.iter().find(|track| {
            track.kind == desired_kind
                && !track.locked
                && (desired_kind == TrackKind::Audio
                    || primary_track_id.is_none()
                    || Some(track.id.as_str()) != primary_track_id)
        });
        let mut commands = Vec::new();
        let (track_id, existing_track) = if let Some(track) = existing {
            (track.id.clone(), Some(track.clone()))
        } else {
            let track_id = format!(
                "{}-track-{}",
                desired_kind_label(desired_kind),
                project.tracks.len() + 1
            );
            commands.push(Command::AddTrack {
                track: Track {
                    id: track_id.clone(),
                    name: if desired_kind == TrackKind::Audio {
                        "Imported audio".into()
                    } else {
                        "Imported video".into()
                    },
                    kind: desired_kind,
                    muted: false,
                    visible: true,
                    solo: false,
                    locked: false,
                    volume: 1.0,
                    volume_keyframes: Vec::new(),
                    ducking: 0.0,
                    height: 42.0,
                    clips: Vec::new(),
                },
                index: None,
            });
            (track_id, None)
        };
        let start = existing_track
            .as_ref()
            .map(|track| find_free_start(track, self.playhead, duration))
            .unwrap_or(self.playhead);
        let id = unique_id("media");
        let clip = Clip {
            id: id.clone(),
            name: PathBuf::from(&path)
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("imported media")
                .into(),
            enabled: true,
            color: None,
            asset: AssetRef {
                path,
                proxy_path: None,
                media_type,
            },
            text_content: None,
            text_style: None,
            timeline_start: start,
            duration,
            source_in: 0.0,
            speed: 1.0,
            maintain_pitch: true,
            reverse: false,
            loop_source: false,
            freeze_frame: None,
            optical_flow: false,
            fit_mode: rustcut::model::FitMode::Fit,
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
        };
        commands.push(Command::AddClip { track_id, clip });
        self.execute(Command::Batch { commands });
        self.selected_clip = Some(id);
    }

    fn start_proxy_generation(&mut self, path: String) {
        let cache_dir = PathBuf::from("out/.cache/proxies");
        if let Err(error) = std::fs::create_dir_all(&cache_dir) {
            self.status = format!("proxy cache creation failed: {error}");
            return;
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        path.hash(&mut hasher);
        let output = cache_dir.join(format!("proxy-{:x}.mp4", hasher.finish()));
        let input = path.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = ProcessCommand::new("ffmpeg")
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-i",
                    &input,
                    "-vf",
                    "scale='min(640,iw)':-2",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "veryfast",
                    "-crf",
                    "30",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "96k",
                    "-movflags",
                    "+faststart",
                ])
                .arg(&output)
                .output()
                .map_err(|error| error.to_string())
                .and_then(|result| {
                    if result.status.success() {
                        Ok(output)
                    } else {
                        Err(String::from_utf8_lossy(&result.stderr).trim().to_owned())
                    }
                });
            let _ = sender.send(result);
        });
        self.proxy_tasks.insert(path, receiver);
        self.status = "generating preview proxy...".into();
    }

    fn start_audio_file(&mut self, path: PathBuf) {
        match AudioPlayback::start(path, self.playhead) {
            Ok(playback) => {
                playback.set_speed(self.playback_rate.abs().max(0.1) as f32);
                self.audio_playback = Some(playback);
                self.status = "playing with mixed project audio".into();
            }
            Err(error) => {
                self.audio_playback = None;
                self.status = format!("audio unavailable; video-only playback: {error}");
            }
        }
    }

    fn sync_audio_playback_rate(&mut self) {
        if let Some(playback) = &self.audio_playback {
            playback.set_speed(self.playback_rate.abs().max(0.1) as f32);
        }
    }

    fn restart_audio_at_playhead(&mut self) {
        let Some(project) = self.project().cloned() else {
            return;
        };
        if self.playback_rate < 0.0 {
            let reversed = reverse_audio_cache_path(&project);
            if reversed.exists() {
                self.start_reversed_audio_file(reversed);
            } else {
                self.request_reverse_audio();
            }
            return;
        }
        let cache_path = audio_cache_path(&project, "out/.cache");
        if cache_path.exists() {
            self.start_audio_file(cache_path);
        }
    }

    fn start_reversed_audio_file(&mut self, path: PathBuf) {
        let duration = self
            .project()
            .map(|project| project.duration())
            .unwrap_or(0.0);
        let offset = (duration - self.playhead).max(0.0);
        match AudioPlayback::start(path, offset) {
            Ok(playback) => {
                playback.set_speed(self.playback_rate.abs().max(0.1) as f32);
                self.audio_playback = Some(playback);
                self.status = "reverse playing with mixed project audio".into();
            }
            Err(error) => {
                self.audio_playback = None;
                self.status = format!("reverse audio unavailable; video-only playback: {error}");
            }
        }
    }

    fn request_reverse_audio(&mut self) {
        let Some(project) = self.project().cloned() else {
            return;
        };
        let revision = project_revision(&project);
        let output = reverse_audio_cache_path(&project);
        if output.exists() {
            self.start_reversed_audio_file(output);
            return;
        }
        if self.reverse_audio_revision == Some(revision) && self.reverse_audio_task.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = render_audio_mix(&project, "out/.cache")
                .map_err(|error| error.to_string())
                .and_then(|mix| reverse_audio_file(&mix, &output).map(|_| output));
            let _ = sender.send(result);
        });
        self.reverse_audio_task = Some(receiver);
        self.reverse_audio_revision = Some(revision);
        self.status = "preparing reversed project audio...".into();
    }

    fn request_playback(&mut self) {
        if self.playing {
            self.playing = false;
            self.playback_rate = 1.0;
            self.pending_play = false;
            self.audio_playback = None;
            return;
        }
        let Some(project) = self.project().cloned() else {
            self.status = "open a project first".into();
            return;
        };
        let revision = project_revision(&project);
        let cache_path = audio_cache_path(&project, "out/.cache");
        if cache_path.exists() {
            self.start_audio_file(cache_path);
            self.playing = true;
            self.playback_rate = self.playback_rate.max(1.0);
            self.pending_play = false;
            return;
        }
        if self.audio_task_revision != Some(revision) || self.audio_task.is_none() {
            let (sender, receiver) = mpsc::channel();
            std::thread::spawn(move || {
                let result =
                    render_audio_mix(&project, "out/.cache").map_err(|error| error.to_string());
                let _ = sender.send(result);
            });
            self.audio_task = Some(receiver);
            self.audio_task_revision = Some(revision);
        }
        self.pending_play = true;
        self.status = "preparing mixed project audio...".into();
    }

    fn project(&self) -> Option<&Project> {
        self.engine.as_ref().map(CommandEngine::project)
    }
}

impl eframe::App for RustcutApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let dropped = ctx.input(|input| input.raw.dropped_files.clone());
        for file in dropped {
            if let Some(path) = file.path {
                self.insert_media_asset(path.to_string_lossy().into_owned());
            }
        }
        let mut preview_finished = None;
        if let Some(receiver) = &self.preview_task {
            match receiver.try_recv() {
                Ok(result) => preview_finished = Some(result),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.preview_task = None,
            }
        }
        if let Some((time, image)) = preview_finished {
            self.preview_task = None;
            if let Some(image) = image {
                if let Some(project) = self.project() {
                    let key = self.preview_cache_key(project, time, self.gpu_preview_enabled);
                    self.cache_preview_frame(key, &image);
                }
                self.preview_image = Some(image.clone());
                self.preview_texture =
                    Some(ctx.load_texture("rustcut-preview", image, egui::TextureOptions::LINEAR));
                self.preview_time = time;
            }
        }
        if self.preview_task.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        let playhead_jump = (self.playhead - self.last_playhead).abs() > 0.5
            || self.playhead < self.last_playhead - 0.05;
        if playhead_jump {
            if !self.playing
                && let Some(project) = self.project()
            {
                let cache_path = audio_cache_path(project, "out/.cache");
                let now = std::time::Instant::now();
                let throttled = self
                    .last_scrub_audio
                    .is_some_and(|last| now.duration_since(last).as_millis() < 120);
                if cache_path.exists() && !throttled {
                    self.scrub_audio = AudioPlayback::start(cache_path, self.playhead).ok();
                    self.scrub_audio_until = Some(now + std::time::Duration::from_millis(180));
                    self.last_scrub_audio = Some(now);
                }
            }
            self.preview_stream = None;
            self.preview_stream_revision = None;
            self.preview_stream_buffer.clear();
        }
        if !self.playing {
            self.preview_stream = None;
            self.preview_stream_revision = None;
            self.preview_stream_buffer.clear();
        }
        if self
            .scrub_audio_until
            .is_some_and(|deadline| std::time::Instant::now() >= deadline)
        {
            self.scrub_audio = None;
            self.scrub_audio_until = None;
        } else if self.scrub_audio_until.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
        if self.preview_stream.is_some()
            && self.project().is_some_and(|project| {
                self.preview_stream_revision != Some(project_revision(project))
            })
        {
            self.preview_stream = None;
            self.preview_stream_revision = None;
            self.preview_stream_buffer.clear();
        }
        if let Some(stream) = &self.preview_stream {
            while let Ok((frame_index, bytes)) = stream.try_recv() {
                let image = ColorImage::from_rgba_unmultiplied(
                    [stream.width as usize, stream.height as usize],
                    &bytes,
                );
                self.preview_stream_buffer.insert(frame_index, image);
            }
            let frame_tolerance = 0.5 / stream.frame_rate.max(1.0);
            let selected = self
                .preview_stream_buffer
                .iter()
                .rfind(|(index, _)| stream.frame_time(**index) <= self.playhead + frame_tolerance)
                .map(|(index, image)| (*index, image.clone()));
            if let Some((frame_index, image)) = selected {
                let frame_time = stream.frame_time(frame_index);
                if (frame_time - self.preview_time).abs() > 0.001 {
                    self.preview_image = Some(image.clone());
                    self.preview_texture = Some(ctx.load_texture(
                        "rustcut-preview-stream",
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                    self.preview_time = frame_time;
                }
            }
            let retain_after = self.playhead - 1.0;
            self.preview_stream_buffer
                .retain(|index, _| stream.frame_time(*index) > retain_after);
        }
        let mut audio_finished = None;
        let mut audio_disconnected = false;
        if let Some(receiver) = &self.audio_task {
            match receiver.try_recv() {
                Ok(result) => audio_finished = Some(result),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => audio_disconnected = true,
            }
        }
        if audio_disconnected {
            self.audio_task = None;
            self.audio_task_revision = None;
            self.pending_play = false;
        }
        if let Some(result) = audio_finished {
            self.audio_task = None;
            self.audio_task_revision = None;
            if self.pending_play {
                self.pending_play = false;
                match result {
                    Ok(path) => {
                        if self.playback_rate < 0.0 {
                            self.request_reverse_audio();
                        } else {
                            self.start_audio_file(path);
                        }
                    }
                    Err(error) => {
                        self.status = format!("audio mix failed; video-only playback: {error}");
                    }
                }
                self.playing = true;
            }
        }
        if self.audio_task.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        let mut reverse_finished = None;
        let mut reverse_disconnected = false;
        if let Some(receiver) = &self.reverse_audio_task {
            match receiver.try_recv() {
                Ok(result) => reverse_finished = Some(result),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => reverse_disconnected = true,
            }
        }
        if reverse_finished.is_some() || reverse_disconnected {
            self.reverse_audio_task = None;
        }
        if let Some(result) = reverse_finished {
            match result {
                Ok(path) => {
                    if self.playing && self.playback_rate < 0.0 {
                        self.start_reversed_audio_file(path);
                    }
                }
                Err(error) => self.status = format!("reverse audio preparation failed: {error}"),
            }
        }
        if self.reverse_audio_task.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }

        let mut motion_finished = Vec::new();
        let mut motion_disconnected = Vec::new();
        for (clip_id, receiver) in &self.motion_track_tasks {
            match receiver.try_recv() {
                Ok(result) => motion_finished.push((clip_id.clone(), result)),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    motion_disconnected.push(clip_id.clone());
                }
            }
        }
        for (clip_id, result) in motion_finished {
            self.motion_track_tasks.remove(&clip_id);
            match result {
                Ok((tracked_clip, tracked_keyframes, track_mask, planar_track, confidence)) => {
                    let tracked_keyframes = if self.motion_position_only && !planar_track {
                        tracked_keyframes
                            .into_iter()
                            .filter(|track| {
                                matches!(track.property.as_str(), "transform.x" | "transform.y")
                            })
                            .collect::<Vec<_>>()
                    } else {
                        tracked_keyframes
                    };
                    if let Some(clip) = self
                        .project()
                        .and_then(|project| project.find_clip(&tracked_clip))
                        .map(|(_, clip)| clip.clone())
                    {
                        let mut keyframes = clip.keyframes.clone();
                        if track_mask {
                            let Some(mask) = clip.mask.clone() else {
                                self.status = "selected clip no longer has a mask".into();
                                continue;
                            };
                            let Some(project) = self.project().cloned() else {
                                continue;
                            };
                            let base_rotation = clip.transform.rotation_degrees;
                            let mut converted = Vec::new();
                            for track in tracked_keyframes {
                                match track.property.as_str() {
                                    "transform.x" => converted.push(KeyframeTrack {
                                        property: "mask.x".into(),
                                        points: track
                                            .points
                                            .into_iter()
                                            .map(|mut point| {
                                                point.value = mask.x
                                                    + (point.value - clip.transform.x)
                                                        / project.canvas.width.max(1) as f64;
                                                point
                                            })
                                            .collect(),
                                    }),
                                    "transform.y" => converted.push(KeyframeTrack {
                                        property: "mask.y".into(),
                                        points: track
                                            .points
                                            .into_iter()
                                            .map(|mut point| {
                                                point.value = mask.y
                                                    + (point.value - clip.transform.y)
                                                        / project.canvas.height.max(1) as f64;
                                                point
                                            })
                                            .collect(),
                                    }),
                                    "transform.scale_x" => converted.push(KeyframeTrack {
                                        property: "mask.width".into(),
                                        points: track
                                            .points
                                            .into_iter()
                                            .map(|mut point| {
                                                point.value = mask.width
                                                    * (point.value
                                                        / clip.transform.scale_x.max(0.000_001));
                                                point
                                            })
                                            .collect(),
                                    }),
                                    "transform.scale_y" => converted.push(KeyframeTrack {
                                        property: "mask.height".into(),
                                        points: track
                                            .points
                                            .into_iter()
                                            .map(|mut point| {
                                                point.value = mask.height
                                                    * (point.value
                                                        / clip.transform.scale_y.max(0.000_001));
                                                point
                                            })
                                            .collect(),
                                    }),
                                    "transform.rotation_degrees" => converted.push(KeyframeTrack {
                                        property: "mask.rotation".into(),
                                        points: track
                                            .points
                                            .into_iter()
                                            .map(|mut point| {
                                                point.value = mask.rotation_degrees + point.value
                                                    - base_rotation;
                                                point
                                            })
                                            .collect(),
                                    }),
                                    _ => {}
                                }
                            }
                            keyframes.retain(|track_keyframes| {
                                !matches!(
                                    track_keyframes.property.as_str(),
                                    "mask.x"
                                        | "mask.y"
                                        | "mask.width"
                                        | "mask.height"
                                        | "mask.rotation"
                                )
                            });
                            keyframes.extend(converted);
                            self.execute(Command::SetKeyframes {
                                clip_id: tracked_clip,
                                keyframes,
                            });
                            self.status = format!(
                                "motion tracking applied to mask keyframes (confidence {:.0}%)",
                                confidence * 100.0
                            );
                        } else {
                            keyframes.retain(|track_keyframes| {
                                if planar_track {
                                    !track_keyframes.property.starts_with("effect.corner_pin.")
                                } else if self.motion_position_only {
                                    !matches!(
                                        track_keyframes.property.as_str(),
                                        "transform.x" | "transform.y"
                                    )
                                } else {
                                    !matches!(
                                        track_keyframes.property.as_str(),
                                        "transform.x"
                                            | "transform.y"
                                            | "transform.scale_x"
                                            | "transform.scale_y"
                                            | "transform.rotation_degrees"
                                    )
                                }
                            });
                            keyframes.extend(tracked_keyframes);
                            if planar_track {
                                let mut effects = clip.effects.clone();
                                if !effects
                                    .iter()
                                    .any(|effect| effect.kind == EffectKind::CornerPin)
                                {
                                    effects.push(make_effect(EffectKind::CornerPin));
                                }
                                self.execute(Command::Batch {
                                    commands: vec![
                                        Command::SetEffects {
                                            clip_id: tracked_clip.clone(),
                                            effects,
                                        },
                                        Command::SetKeyframes {
                                            clip_id: tracked_clip,
                                            keyframes,
                                        },
                                    ],
                                });
                                self.status = format!(
                                    "planar tracking applied to corner pin (confidence {:.0}%)",
                                    confidence * 100.0
                                );
                            } else {
                                self.execute(Command::SetKeyframes {
                                    clip_id: tracked_clip,
                                    keyframes,
                                });
                                self.status = if self.motion_position_only {
                                    format!(
                                        "auto-reframe position keyframes applied (confidence {:.0}%)",
                                        confidence * 100.0
                                    )
                                } else {
                                    format!(
                                        "motion tracking applied to transform keyframes (confidence {:.0}%)",
                                        confidence * 100.0
                                    )
                                };
                            }
                        }
                    }
                }
                Err(error) => self.status = format!("motion tracking failed: {error}"),
            }
        }
        for clip_id in motion_disconnected {
            self.motion_track_tasks.remove(&clip_id);
        }
        if !self.motion_track_tasks.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }

        let mut loudness_finished = None;
        let mut loudness_disconnected = false;
        if let Some(receiver) = &self.loudness_task {
            match receiver.try_recv() {
                Ok(result) => loudness_finished = Some(result),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => loudness_disconnected = true,
            }
        }
        if let Some(result) = loudness_finished {
            self.loudness_task = None;
            match result {
                Ok(lufs) => {
                    self.project_loudness = Some(lufs);
                    self.status = format!("project loudness {lufs:.1} LUFS");
                }
                Err(error) => self.status = format!("loudness measurement failed: {error}"),
            }
        }
        if loudness_disconnected {
            self.loudness_task = None;
        }
        if self.loudness_task.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }

        let mut beat_finished = None;
        let mut beat_disconnected = false;
        if let Some(receiver) = &self.beat_task {
            match receiver.try_recv() {
                Ok(result) => beat_finished = Some(result),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => beat_disconnected = true,
            }
        }
        if let Some(result) = beat_finished {
            self.beat_task = None;
            match result {
                Ok((clip_id, times)) => self.apply_detected_beats(clip_id, times),
                Err(error) => self.status = format!("beat detection failed: {error}"),
            }
        }
        if beat_disconnected {
            self.beat_task = None;
        }
        if self.beat_task.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }

        let mut scene_finished = None;
        let mut scene_disconnected = false;
        if let Some(receiver) = &self.scene_task {
            match receiver.try_recv() {
                Ok(result) => scene_finished = Some(result),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => scene_disconnected = true,
            }
        }
        if scene_finished.is_some() || scene_disconnected {
            self.scene_task = None;
        }
        if let Some(result) = scene_finished {
            match result {
                Ok((clip_id, times)) => self.apply_scene_cuts(clip_id, times),
                Err(error) => self.status = format!("scene detection failed: {error}"),
            }
        }
        if self.scene_task.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }

        let mut silence_finished = None;
        let mut silence_disconnected = false;
        if let Some(receiver) = &self.silence_task {
            match receiver.try_recv() {
                Ok(result) => silence_finished = Some(result),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => silence_disconnected = true,
            }
        }
        if silence_finished.is_some() || silence_disconnected {
            self.silence_task = None;
        }
        if let Some(result) = silence_finished {
            match result {
                Ok((clip_id, silences)) => self.apply_silence_cut(clip_id, silences),
                Err(error) => self.status = format!("silence analysis failed: {error}"),
            }
        }
        if self.silence_task.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }

        let mut multicam_sync_finished = None;
        let mut multicam_sync_disconnected = false;
        if let Some(receiver) = &self.multicam_sync_task {
            match receiver.try_recv() {
                Ok(result) => multicam_sync_finished = Some(result),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => multicam_sync_disconnected = true,
            }
        }
        if multicam_sync_finished.is_some() || multicam_sync_disconnected {
            self.multicam_sync_task = None;
        }
        if let Some(result) = multicam_sync_finished {
            match result {
                Ok(positions) => {
                    let mut commands = Vec::new();
                    for (clip_id, new_start) in positions {
                        if let Some((track, clip)) = self
                            .project()
                            .and_then(|project| project.find_clip(&clip_id))
                            .map(|(track, clip)| (track.clone(), clip.clone()))
                            && (clip.timeline_start - new_start).abs() > 0.000_001
                        {
                            commands.push(Command::MoveClip {
                                clip_id,
                                target_track_id: track.id,
                                new_start,
                            });
                        }
                    }
                    if commands.is_empty() {
                        self.status = "multicam angles already synchronized".into();
                    } else {
                        self.execute(Command::Batch { commands });
                        self.status = "multicam angles synchronized by audio".into();
                    }
                }
                Err(error) => {
                    self.status = format!("multicam synchronization failed: {error}");
                }
            }
        }
        if self.multicam_sync_task.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }

        let mut sync_finished = None;
        let mut sync_disconnected = false;
        if let Some(receiver) = &self.audio_sync_task {
            match receiver.try_recv() {
                Ok(result) => sync_finished = Some(result),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => sync_disconnected = true,
            }
        }
        if sync_finished.is_some() || sync_disconnected {
            self.audio_sync_task = None;
        }
        if let Some(result) = sync_finished {
            match result {
                Ok((clip_id, delay)) => {
                    if let Some((track, clip)) = self
                        .project()
                        .and_then(|project| project.find_clip(&clip_id))
                        .map(|(track, clip)| (track.clone(), clip.clone()))
                    {
                        let new_start =
                            (clip.timeline_start - delay / clip.speed.max(0.000_001)).max(0.0);
                        self.execute(Command::MoveClip {
                            clip_id,
                            target_track_id: track.id,
                            new_start,
                        });
                        self.status = format!("audio synchronized by {delay:.3}s");
                    }
                }
                Err(error) => self.status = format!("audio synchronization failed: {error}"),
            }
        }
        if self.audio_sync_task.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }

        let mut caption_finished = None;
        let mut caption_disconnected = false;
        if let Some(receiver) = &self.caption_task {
            match receiver.try_recv() {
                Ok(result) => caption_finished = Some(result),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => caption_disconnected = true,
            }
        }
        if caption_finished.is_some() || caption_disconnected {
            self.caption_task = None;
        }
        if let Some(result) = caption_finished {
            match result {
                Ok(captions) => self.add_caption_clips(captions),
                Err(error) => self.status = format!("auto captions failed: {error}"),
            }
        }
        if self.caption_task.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }

        let mut tts_finished = None;
        let mut tts_disconnected = false;
        if let Some(receiver) = &self.tts_task {
            match receiver.try_recv() {
                Ok(result) => tts_finished = Some(result),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => tts_disconnected = true,
            }
        }
        if tts_finished.is_some() || tts_disconnected {
            self.tts_task = None;
        }
        if let Some(result) = tts_finished {
            match result {
                Ok(path) => {
                    if let Some(start) = self
                        .selected_clip
                        .as_deref()
                        .and_then(|selected| {
                            self.project()
                                .and_then(|project| project.find_clip(selected))
                        })
                        .map(|(_, clip)| clip.timeline_start)
                    {
                        self.playhead = start;
                    }
                    self.insert_media_asset(path);
                    self.status = "speech audio inserted".into();
                }
                Err(error) => self.status = format!("speech synthesis failed: {error}"),
            }
        }
        if self.tts_task.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }

        let mut waveform_finished = Vec::new();
        let mut waveform_disconnected = Vec::new();
        for (path, receiver) in &self.waveform_tasks {
            match receiver.try_recv() {
                Ok(result) => waveform_finished.push((path.clone(), result)),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => waveform_disconnected.push(path.clone()),
            }
        }
        for (path, result) in waveform_finished {
            self.waveform_tasks.remove(&path);
            match result {
                Ok(peaks) => {
                    self.waveforms.insert(path, peaks);
                }
                Err(_) => {
                    self.waveform_failures.insert(path);
                }
            }
        }
        for path in waveform_disconnected {
            self.waveform_tasks.remove(&path);
        }
        let mut loudness_finished = Vec::new();
        let mut loudness_disconnected = Vec::new();
        for (path, receiver) in &self.loudness_tasks {
            match receiver.try_recv() {
                Ok(result) => loudness_finished.push((path.clone(), result)),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => loudness_disconnected.push(path.clone()),
            }
        }
        for (path, result) in loudness_finished {
            self.loudness_tasks.remove(&path);
            match result {
                Ok(value) => {
                    self.loudness.insert(path, value);
                }
                Err(_) => {
                    self.loudness_failures.insert(path);
                }
            }
        }
        for path in loudness_disconnected {
            self.loudness_tasks.remove(&path);
        }
        if !self.waveform_tasks.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }

        let mut proxy_finished = Vec::new();
        let mut proxy_disconnected = Vec::new();
        for (path, receiver) in &self.proxy_tasks {
            match receiver.try_recv() {
                Ok(result) => proxy_finished.push((path.clone(), result)),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => proxy_disconnected.push(path.clone()),
            }
        }
        for (path, result) in proxy_finished {
            self.proxy_tasks.remove(&path);
            match result {
                Ok(proxy_path) => {
                    self.execute(Command::SetAssetProxy {
                        source_path: path,
                        proxy_path: Some(proxy_path.to_string_lossy().into_owned()),
                    });
                    self.status = "proxy generated for preview playback".into();
                }
                Err(error) => self.status = format!("proxy generation failed: {error}"),
            }
        }
        for path in proxy_disconnected {
            self.proxy_tasks.remove(&path);
        }
        if !self.proxy_tasks.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }

        let mut thumbnail_finished = Vec::new();
        let mut thumbnail_disconnected = Vec::new();
        for (key, receiver) in &self.thumbnail_tasks {
            match receiver.try_recv() {
                Ok(result) => thumbnail_finished.push((key.clone(), result)),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => thumbnail_disconnected.push(key.clone()),
            }
        }
        for (key, result) in thumbnail_finished {
            self.thumbnail_tasks.remove(&key);
            if let Ok(image) = result {
                let texture = ctx.load_texture(format!("thumb-{key}"), image, Default::default());
                self.thumbnail_textures.insert(key, texture);
            }
        }
        for key in thumbnail_disconnected {
            self.thumbnail_tasks.remove(&key);
        }
        if !self.thumbnail_tasks.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }

        if let Some(project) = self.project() {
            let revision = project_revision(project);
            if self.autosave_revision.is_none() {
                self.autosave_revision = Some(revision);
                self.last_autosave = std::time::Instant::now();
            } else if self.autosave_revision != Some(revision)
                && self.last_autosave.elapsed() >= std::time::Duration::from_secs(5)
            {
                let autosave_path = self.autosave_path();
                if project.save_json(&autosave_path).is_ok() {
                    self.autosave_revision = Some(revision);
                    self.last_autosave = std::time::Instant::now();
                }
            }
        }

        let mut export_finished = None;
        if let Some(receiver) = &self.export_task {
            if let Ok(result) = receiver.try_recv() {
                export_finished = Some(result);
            }
        }
        if let Some(result) = export_finished {
            self.export_task = None;
            self.export_cancelled = None;
            self.export_progress = None;
            self.status = match result {
                Ok(report) => format!(
                    "exported {} clips in {:.3}s",
                    report.rendered_clips, report.duration_seconds
                ),
                Err(error) => format!("export failed: {error}"),
            };
        }
        if self.export_task.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        let mut batch_finished = None;
        if let Some(receiver) = &self.batch_export_task
            && let Ok(result) = receiver.try_recv()
        {
            batch_finished = Some(result);
        }
        if let Some(result) = batch_finished {
            self.batch_export_task = None;
            self.status = match result {
                Ok(reports) => format!("social batch exported {} aspect versions", reports.len()),
                Err(error) => format!("social batch export failed: {error}"),
            };
        }
        if self.batch_export_task.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
        let space_pressed = ctx.input(|input| input.key_pressed(egui::Key::Space));
        if space_pressed && !ctx.wants_keyboard_input() {
            self.request_playback();
        }
        if self.playing {
            let dt = f64::from(ctx.input(|input| input.stable_dt));
            self.playhead += dt * self.playback_rate;
            if let Some(project) = self.project() {
                let duration = project.duration();
                let (range_start, range_end) =
                    if self.loop_range_enabled && self.loop_end > self.loop_start {
                        (
                            self.loop_start.clamp(0.0, duration),
                            self.loop_end.clamp(0.0, duration),
                        )
                    } else {
                        (0.0, duration)
                    };
                if self.playhead <= range_start && self.playback_rate < 0.0 {
                    if self.loop_playback && range_end > range_start {
                        self.playhead = range_end;
                        self.preview_time = -1.0;
                        self.restart_audio_at_playhead();
                    } else {
                        self.playhead = range_start;
                        self.playing = false;
                        self.playback_rate = 1.0;
                        self.audio_playback = None;
                        self.pending_play = false;
                    }
                } else if self.playhead >= range_end {
                    if self.loop_playback && range_end > range_start {
                        self.playhead = range_start;
                        self.preview_time = -1.0;
                        self.restart_audio_at_playhead();
                    } else {
                        self.playhead = range_end;
                        self.playing = false;
                        self.playback_rate = 1.0;
                        self.audio_playback = None;
                        self.pending_play = false;
                    }
                }
            }
            ctx.request_repaint();
        }
        if !ctx.wants_keyboard_input() {
            if ctx.input(|input| input.key_pressed(egui::Key::Questionmark)) {
                self.show_help = !self.show_help;
            }
            let undo = ctx.input(|input| {
                input.key_pressed(egui::Key::Z) && input.modifiers.ctrl && !input.modifiers.shift
            });
            let redo = ctx.input(|input| {
                (input.key_pressed(egui::Key::Y) && input.modifiers.ctrl)
                    || (input.key_pressed(egui::Key::Z)
                        && input.modifiers.ctrl
                        && input.modifiers.shift)
            });
            if undo {
                if let Some(engine) = &mut self.engine {
                    if !engine.undo() {
                        self.status = "nothing to undo".into();
                    }
                }
            }
            if redo {
                if let Some(engine) = &mut self.engine {
                    if !engine.redo() {
                        self.status = "nothing to redo".into();
                    }
                }
            }
            if ctx.input(|input| input.key_pressed(egui::Key::S) && input.modifiers.ctrl) {
                self.save_project();
            }
            if ctx.input(|input| input.key_pressed(egui::Key::C) && input.modifiers.ctrl) {
                self.copy_selected();
            }
            if ctx.input(|input| input.key_pressed(egui::Key::V) && input.modifiers.ctrl) {
                self.paste_clip();
            }
            if ctx.input(|input| input.key_pressed(egui::Key::E) && input.modifiers.ctrl) {
                self.start_export();
            }
            if ctx.input(|input| {
                input.key_pressed(egui::Key::B) && input.modifiers.ctrl && !input.modifiers.shift
            }) {
                self.split_selected_at_playhead();
            }
            if ctx.input(|input| {
                input.key_pressed(egui::Key::B) && input.modifiers.ctrl && input.modifiers.shift
            }) {
                self.split_all_at_playhead();
            }
            if ctx.input(|input| {
                input.key_pressed(egui::Key::Delete) || input.key_pressed(egui::Key::Backspace)
            }) {
                self.delete_selected();
            }
            if ctx.input(|input| input.key_pressed(egui::Key::A) && input.modifiers.ctrl) {
                if let Some(project) = self.project() {
                    self.selected_clips = project
                        .tracks
                        .iter()
                        .flat_map(|track| track.clips.iter().map(|clip| clip.id.clone()))
                        .collect();
                    self.selected_clip = self.selected_clips.first().cloned();
                    self.status = format!("selected {} clips", self.selected_clips.len());
                }
            }
            if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                self.selected_clip = None;
                self.selected_clips.clear();
            }
            if ctx.input(|input| input.key_pressed(egui::Key::I) && !input.modifiers.ctrl) {
                self.loop_start = self.playhead;
                self.loop_range_enabled = true;
                if self.loop_end <= self.loop_start
                    && let Some(project) = self.project()
                {
                    self.loop_end = project.duration();
                }
            }
            if ctx.input(|input| input.key_pressed(egui::Key::O) && !input.modifiers.ctrl) {
                self.loop_end = self.playhead;
                self.loop_range_enabled = true;
            }
            if ctx.input(|input| input.key_pressed(egui::Key::M) && !input.modifiers.ctrl) {
                if let Some(project) = self.project() {
                    self.execute(Command::AddMarker {
                        marker: Marker {
                            id: unique_id("marker"),
                            name: format!("M{}", project.markers.len() + 1),
                            time: self.playhead,
                            color: "#ffcc33".into(),
                        },
                    });
                }
            }
            if ctx.input(|input| input.key_pressed(egui::Key::OpenBracket)) {
                if let Some(project) = self.project()
                    && let Some(marker) = project
                        .markers
                        .iter()
                        .filter(|marker| marker.time < self.playhead - 0.000_001)
                        .max_by(|a, b| a.time.total_cmp(&b.time))
                {
                    self.playhead = marker.time;
                    self.restart_audio_at_playhead();
                }
            }
            if ctx.input(|input| input.key_pressed(egui::Key::CloseBracket)) {
                if let Some(project) = self.project()
                    && let Some(marker) = project
                        .markers
                        .iter()
                        .filter(|marker| marker.time > self.playhead + 0.000_001)
                        .min_by(|a, b| a.time.total_cmp(&b.time))
                {
                    self.playhead = marker.time;
                    self.restart_audio_at_playhead();
                }
            }
            if ctx.input(|input| input.key_pressed(egui::Key::Equals)) {
                self.timeline_zoom = (self.timeline_zoom * 1.25).clamp(1.0, 24.0);
            }
            if ctx.input(|input| input.key_pressed(egui::Key::Minus)) {
                self.timeline_zoom = (self.timeline_zoom / 1.25).clamp(1.0, 24.0);
            }
            if ctx.input(|input| input.key_pressed(egui::Key::K)) {
                self.playing = false;
                self.playback_rate = 1.0;
                self.pending_play = false;
                self.audio_playback = None;
            }
            if ctx.input(|input| input.key_pressed(egui::Key::L)) {
                if !self.playing {
                    self.request_playback();
                } else if self.playback_rate < 0.0 {
                    self.playback_rate = 1.0;
                    self.restart_audio_at_playhead();
                } else {
                    self.playback_rate = (self.playback_rate * 2.0).min(8.0);
                }
                self.sync_audio_playback_rate();
            }
            if ctx.input(|input| input.key_pressed(egui::Key::J)) {
                if self.playing && self.playback_rate < 0.0 {
                    self.playback_rate = (self.playback_rate * 2.0).max(-8.0);
                } else {
                    self.playing = true;
                    self.playback_rate = -1.0;
                    self.pending_play = false;
                    self.audio_playback = None;
                    self.request_reverse_audio();
                }
            }
            for (key, angle) in [
                (egui::Key::Num1, 1),
                (egui::Key::Num2, 2),
                (egui::Key::Num3, 3),
                (egui::Key::Num4, 4),
                (egui::Key::Num5, 5),
                (egui::Key::Num6, 6),
                (egui::Key::Num7, 7),
                (egui::Key::Num8, 8),
                (egui::Key::Num9, 9),
            ] {
                if ctx.input(|input| input.key_pressed(key)) {
                    self.multicam_cut(angle);
                }
            }
            let frame_step = self
                .project()
                .map(|project| 1.0 / project.frame_rate.max(1.0))
                .unwrap_or(1.0 / 30.0);
            let alt_left =
                ctx.input(|input| input.key_pressed(egui::Key::ArrowLeft) && input.modifiers.alt);
            let alt_right =
                ctx.input(|input| input.key_pressed(egui::Key::ArrowRight) && input.modifiers.alt);
            if (alt_left || alt_right) && self.selected_clip.is_some() {
                let direction = if alt_left { -1.0 } else { 1.0 };
                if let Some((track, clip)) = self
                    .project()
                    .and_then(|project| project.find_clip(self.selected_clip.as_deref().unwrap()))
                    .map(|(track, clip)| (track.clone(), clip.clone()))
                {
                    self.execute(Command::MoveClip {
                        clip_id: clip.id,
                        target_track_id: track.id,
                        new_start: (clip.timeline_start + direction * frame_step).max(0.0),
                    });
                }
            } else if ctx.input(|input| input.key_pressed(egui::Key::ArrowLeft)) {
                let multiplier = if ctx.input(|input| input.modifiers.shift) {
                    10.0
                } else {
                    1.0
                };
                self.playhead = (self.playhead - frame_step * multiplier).max(0.0);
                if self.playing && self.playback_rate.abs() > 0.0 {
                    self.restart_audio_at_playhead();
                }
            }
            if ctx.input(|input| input.key_pressed(egui::Key::ArrowRight) && !input.modifiers.alt) {
                let multiplier = if ctx.input(|input| input.modifiers.shift) {
                    10.0
                } else {
                    1.0
                };
                let duration = self
                    .project()
                    .map(|project| project.duration())
                    .unwrap_or(0.0);
                self.playhead = (self.playhead + frame_step * multiplier).min(duration);
                if self.playing && self.playback_rate.abs() > 0.0 {
                    self.restart_audio_at_playhead();
                }
            }
        }

        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading("Rustcut");
                ui.separator();
                ui.label("project");
                ui.add(egui::TextEdit::singleline(&mut self.project_path).desired_width(150.0));
                if ui.small_button("browse").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Rustcut project", &["json"])
                        .pick_file()
                    {
                        self.project_path = path.to_string_lossy().into_owned();
                    }
                }
                if ui.button("New").clicked() {
                    self.engine = Some(CommandEngine::new(Project::new(
                        "untitled-project",
                        "Untitled project",
                        1280,
                        720,
                        30.0,
                    )));
                    self.selected_clip = None;
                    self.playhead = 0.0;
                    self.autosave_revision = None;
                    self.last_autosave = std::time::Instant::now();
                    self.preview_texture = None;
                    self.playing = false;
                    self.pending_play = false;
                    self.audio_playback = None;
                    self.status = "new empty project; import media or add text".into();
                }
                if ui.button("Open").clicked() {
                    let path = PathBuf::from(self.project_path.clone());
                    self.navigation_stack.clear();
                    self.open_project(path);
                }
                if !self.navigation_stack.is_empty() && ui.small_button("back").clicked() {
                    self.navigate_back();
                }
                if PathBuf::from(self.autosave_path()).exists()
                    && ui.small_button("Recover autosave").clicked()
                {
                    self.recover_autosave();
                }
                if ui.small_button("Open backup").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Rustcut project", &["json"])
                        .set_directory(self.project_backup_dir())
                        .pick_file()
                    {
                        self.navigation_stack.clear();
                        self.open_project(path);
                    }
                }
                if ui.button("Save").clicked() {
                    self.save_project();
                }
                if ui.small_button("settings").clicked() {
                    self.show_settings = !self.show_settings;
                }
                if ui.button("Undo").clicked() {
                    if let Some(engine) = &mut self.engine {
                        if !engine.undo() {
                            self.status = "nothing to undo".into();
                        }
                    }
                }
                if ui.button("Redo").clicked() {
                    if let Some(engine) = &mut self.engine {
                        if !engine.redo() {
                            self.status = "nothing to redo".into();
                        }
                    }
                }
                ui.separator();
                ui.label("export");
                ui.add(egui::TextEdit::singleline(&mut self.export_path).desired_width(110.0));
                if ui.small_button("browse").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("MP4 video", &["mp4"])
                        .set_file_name("export.mp4")
                        .save_file()
                    {
                        self.export_path = path.to_string_lossy().into_owned();
                    }
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.export_video_codec).desired_width(58.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.export_pixel_format).desired_width(58.0),
                );
                ui.add(egui::TextEdit::singleline(&mut self.export_preset).desired_width(58.0));
                ui.add(egui::DragValue::new(&mut self.export_crf).range(0..=51));
                ui.add(
                    egui::TextEdit::singleline(&mut self.export_audio_codec).desired_width(40.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.export_audio_bitrate).desired_width(45.0),
                );
                ui.checkbox(&mut self.export_normalize_audio, "normalize");
                ui.checkbox(&mut self.export_tone_map_hdr, "tone map");
                ui.checkbox(&mut self.export_embed_subtitles, "subtitles");
                ui.add(
                    egui::TextEdit::singleline(&mut self.export_fps)
                        .desired_width(36.0)
                        .hint_text("fps"),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.export_watermark)
                        .hint_text("watermark")
                        .desired_width(110.0),
                );
                ui.checkbox(&mut self.gpu_export, "GPU export");
                egui::ComboBox::from_label("color")
                    .selected_text(self.export_color_space.clone())
                    .show_ui(ui, |ui| {
                        for value in ["bt709", "bt2020pq", "bt2020hlg"] {
                            ui.selectable_value(&mut self.export_color_space, value.into(), value);
                        }
                    });
                egui::ComboBox::from_label("preset")
                    .selected_text("choose")
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(false, "web balanced").clicked() {
                            self.export_video_codec = "libx264".into();
                            self.export_pixel_format = "yuv420p".into();
                            self.export_preset = "veryfast".into();
                            self.export_crf = 20;
                            self.export_audio_codec = "aac".into();
                            self.export_audio_bitrate = "160k".into();
                            self.export_color_space = "bt709".into();
                        }
                        if ui.selectable_label(false, "high quality").clicked() {
                            self.export_video_codec = "libx264".into();
                            self.export_pixel_format = "yuv420p".into();
                            self.export_preset = "slow".into();
                            self.export_crf = 16;
                            self.export_audio_codec = "aac".into();
                            self.export_audio_bitrate = "256k".into();
                            self.export_color_space = "bt709".into();
                        }
                        if ui.selectable_label(false, "prores master").clicked() {
                            self.export_path = replace_extension(&self.export_path, "mov");
                            self.export_video_codec = "prores_ks".into();
                            self.export_pixel_format = "yuv422p10le".into();
                            self.export_preset = "veryfast".into();
                            self.export_crf = 0;
                            self.export_audio_codec = "pcm_s16le".into();
                            self.export_audio_bitrate = "1536k".into();
                        }
                        if ui.selectable_label(false, "prores alpha").clicked() {
                            self.export_path = replace_extension(&self.export_path, "mov");
                            self.export_video_codec = "prores_ks".into();
                            self.export_pixel_format = "yuva444p10le".into();
                            self.export_preset = "veryfast".into();
                            self.export_crf = 0;
                            self.export_audio_codec = "pcm_s16le".into();
                            self.export_audio_bitrate = "1536k".into();
                        }
                        if ui.selectable_label(false, "webm vp9").clicked() {
                            self.export_path = replace_extension(&self.export_path, "webm");
                            self.export_video_codec = "libvpx-vp9".into();
                            self.export_pixel_format = "yuv420p".into();
                            self.export_preset = "veryfast".into();
                            self.export_crf = 24;
                            self.export_audio_codec = "libopus".into();
                            self.export_audio_bitrate = "128k".into();
                            self.export_color_space = "bt709".into();
                        }
                        if ui.selectable_label(false, "av1 webm").clicked() {
                            self.export_path = replace_extension(&self.export_path, "webm");
                            self.export_video_codec = "libaom-av1".into();
                            self.export_pixel_format = "yuv420p".into();
                            self.export_preset = "veryfast".into();
                            self.export_crf = 32;
                            self.export_audio_codec = "libopus".into();
                            self.export_audio_bitrate = "128k".into();
                            self.export_color_space = "bt709".into();
                        }
                        if ui.selectable_label(false, "webm alpha").clicked() {
                            self.export_path = replace_extension(&self.export_path, "webm");
                            self.export_video_codec = "libvpx-vp9".into();
                            self.export_pixel_format = "yuva420p".into();
                            self.export_preset = "veryfast".into();
                            self.export_crf = 28;
                            self.export_audio_codec = "libopus".into();
                            self.export_audio_bitrate = "128k".into();
                            self.export_color_space = "bt709".into();
                        }
                        if ui.selectable_label(false, "cuda h264").clicked() {
                            self.export_video_codec = "h264_nvenc".into();
                            self.export_pixel_format = "yuv420p".into();
                            self.export_preset = "p4".into();
                            self.export_crf = 20;
                            self.export_audio_codec = "aac".into();
                            self.export_audio_bitrate = "192k".into();
                            self.export_color_space = "bt709".into();
                        }
                        if ui.selectable_label(false, "cuda hevc").clicked() {
                            self.export_video_codec = "hevc_nvenc".into();
                            self.export_pixel_format = "yuv420p".into();
                            self.export_preset = "p5".into();
                            self.export_crf = 22;
                            self.export_audio_codec = "aac".into();
                            self.export_audio_bitrate = "192k".into();
                            self.export_color_space = "bt709".into();
                        }
                        if ui.selectable_label(false, "hdr hevc").clicked() {
                            self.export_video_codec = "libx265".into();
                            self.export_pixel_format = "yuv420p10le".into();
                            self.export_color_space = "bt2020pq".into();
                            self.export_preset = "medium".into();
                            self.export_crf = 20;
                            self.export_audio_codec = "aac".into();
                            self.export_audio_bitrate = "192k".into();
                        }
                        if ui.selectable_label(false, "gif").clicked() {
                            self.export_path = replace_extension(&self.export_path, "gif");
                            self.export_video_codec = "libx264".into();
                            self.export_pixel_format = "yuv420p".into();
                            self.export_preset = "veryfast".into();
                            self.export_crf = 20;
                            self.export_audio_codec = "aac".into();
                            self.export_audio_bitrate = "128k".into();
                            self.export_color_space = "bt709".into();
                        }
                        if ui.selectable_label(false, "small file").clicked() {
                            self.export_video_codec = "libx264".into();
                            self.export_pixel_format = "yuv420p".into();
                            self.export_preset = "faster".into();
                            self.export_crf = 26;
                            self.export_audio_codec = "aac".into();
                            self.export_audio_bitrate = "96k".into();
                            self.export_color_space = "bt709".into();
                        }
                    });
                ui.horizontal(|ui| {
                    ui.label("scale");
                    for scale in [0.25, 0.5, 0.75, 1.0, 1.5, 2.0] {
                        ui.selectable_value(
                            &mut self.export_scale,
                            scale,
                            format!("{:.0}%", scale * 100.0),
                        );
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("size");
                    ui.add(
                        egui::DragValue::new(&mut self.export_width)
                            .range(0..=7680)
                            .prefix("w "),
                    );
                    ui.add(
                        egui::DragValue::new(&mut self.export_height)
                            .range(0..=4320)
                            .prefix("h "),
                    );
                    if ui.small_button("clear").clicked() {
                        self.export_width = 0;
                        self.export_height = 0;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("aspect");
                    for aspect in ["original", "square", "vertical", "portrait"] {
                        ui.selectable_value(&mut self.export_aspect, aspect.into(), aspect);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("render threads");
                    for workers in [1usize, 2, 4, 8] {
                        ui.selectable_value(&mut self.export_workers, workers, workers.to_string());
                    }
                });
                ui.checkbox(&mut self.export_range_enabled, "range");
                if self.export_range_enabled {
                    ui.add(egui::DragValue::new(&mut self.export_range_start).speed(0.1));
                    ui.add(egui::DragValue::new(&mut self.export_range_end).speed(0.1));
                }
                if ui.small_button("frame").clicked() {
                    self.export_current_frame();
                }
                if ui.small_button("gpu frame").clicked() {
                    self.export_current_frame_gpu();
                }
                let export_button = ui.add_enabled(
                    self.export_task.is_none(),
                    egui::Button::new(if self.export_task.is_some() {
                        "Exporting..."
                    } else {
                        "Export"
                    }),
                );
                if export_button.clicked() {
                    self.start_export();
                }
                if ui
                    .add_enabled(
                        self.export_task.is_none() && self.batch_export_task.is_none(),
                        egui::Button::new("social batch"),
                    )
                    .clicked()
                {
                    self.start_social_batch_export();
                }
                if self.export_task.is_some() && ui.small_button("cancel").clicked() {
                    if let Some(cancelled) = &self.export_cancelled {
                        cancelled.store(true, Ordering::Relaxed);
                        self.status = "cancelling export...".into();
                    }
                }
                if let Some(progress) = &self.export_progress {
                    ui.add(
                        egui::ProgressBar::new(progress.fraction())
                            .desired_width(90.0)
                            .text(progress.stage()),
                    );
                }
            });
            ui.horizontal(|ui| {
                if ui.small_button("+video track").clicked() {
                    self.add_empty_track(TrackKind::Video);
                }
                if ui.small_button("+audio track").clicked() {
                    self.add_empty_track(TrackKind::Audio);
                }
                if ui.small_button("+sticker track").clicked() {
                    self.add_empty_track(TrackKind::Sticker);
                }
                if ui.small_button("+adjust track").clicked() {
                    self.add_empty_track(TrackKind::Adjustment);
                }
                ui.separator();
                if ui.button("Add text").clicked() {
                    self.add_text_clip();
                }
                if ui.small_button("title").clicked() {
                    self.add_text_template("title");
                }
                if ui.small_button("lower third").clicked() {
                    self.add_text_template("lower-third");
                }
                if ui.small_button("caption").clicked() {
                    self.add_text_template("caption");
                }
                if ui.small_button("social template").clicked() {
                    self.insert_social_hook_template();
                }
                if ui.button("Add adjustment").clicked() {
                    self.add_adjustment_clip();
                }
                if ui.small_button("+rect sticker").clicked() {
                    self.add_shape_clip("rectangle");
                }
                if ui.small_button("+circle sticker").clicked() {
                    self.add_shape_clip("circle");
                }
                ui.separator();
                ui.label("media path");
                ui.add(egui::TextEdit::singleline(&mut self.import_path).desired_width(220.0));
                if ui.small_button("browse").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter(
                            "media",
                            &[
                                "mp4", "mov", "mkv", "webm", "mp3", "wav", "aac", "png", "jpg",
                                "jpeg",
                            ],
                        )
                        .pick_file()
                    {
                        self.import_path = path.to_string_lossy().into_owned();
                    }
                }
                if ui.button("Import media").clicked() {
                    self.import_media_clip();
                }
                if ui
                    .small_button(if self.voiceover_recording.is_some() {
                        "stop voiceover"
                    } else {
                        "record voiceover"
                    })
                    .clicked()
                {
                    self.toggle_voiceover_recording();
                }
            });
        });

        let mut media_entries = Vec::new();
        if let Some(project) = self.project() {
            let mut assets = BTreeMap::new();
            for clip in project.tracks.iter().flat_map(|track| track.clips.iter()) {
                if !clip.asset.path.is_empty() {
                    assets
                        .entry(clip.asset.path.clone())
                        .or_insert(clip.asset.media_type);
                }
            }
            for (path, media_type) in assets {
                if !self.media_info_cache.contains_key(&path)
                    && !self.media_info_errors.contains_key(&path)
                {
                    match probe_media(&path) {
                        Ok(info) => {
                            self.media_info_cache.insert(path.clone(), info);
                        }
                        Err(error) => {
                            self.media_info_errors
                                .insert(path.clone(), error.to_string());
                        }
                    }
                }
                media_entries.push((
                    path.clone(),
                    media_type,
                    self.media_info_cache.get(&path).cloned(),
                    self.media_info_errors.get(&path).cloned(),
                ));
            }
        }

        let media_filter_lower = self.media_filter.to_lowercase();
        if !media_filter_lower.is_empty() {
            media_entries
                .retain(|(path, _, _, _)| path.to_lowercase().contains(&media_filter_lower));
        }

        egui::SidePanel::left("media_browser")
            .default_width(165.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.heading("Media");
                ui.add(
                    egui::TextEdit::singleline(&mut self.media_filter)
                        .hint_text("filter media")
                        .desired_width(145.0),
                );
                ui.checkbox(&mut self.auto_proxy, "auto proxy");
                ui.horizontal(|ui| {
                    if ui.small_button("import captions").clicked() {
                        self.import_captions();
                    }
                    let auto_label = if self.caption_task.is_some() {
                        "transcribing..."
                    } else {
                        "auto captions"
                    };
                    if ui.small_button(auto_label).clicked() {
                        self.start_auto_captions();
                    }
                    if ui.small_button("export captions").clicked() {
                        self.export_captions();
                    }
                });
                if media_entries.is_empty() {
                    ui.label("import media to build the project asset bin");
                }
                for (path, media_type, info, error) in media_entries {
                    ui.group(|ui| {
                        let name = PathBuf::from(&path)
                            .file_name()
                            .and_then(|value| value.to_str())
                            .unwrap_or(path.as_str())
                            .to_owned();
                        ui.label(name);
                        ui.label(format!("{media_type:?}"));
                        if matches!(media_type, AssetType::Video | AssetType::Image) {
                            let key = format!("media-browser:{path}");
                            if let Some(texture) = self.thumbnail_textures.get(&key) {
                                ui.image((texture.id(), Vec2::new(128.0, 72.0)));
                            } else {
                                let task_path = path.clone();
                                let time = info
                                    .as_ref()
                                    .map(|media| media.duration * 0.5)
                                    .unwrap_or(0.5);
                                if let Entry::Vacant(entry) = self.thumbnail_tasks.entry(key) {
                                    let (sender, receiver) = mpsc::channel();
                                    std::thread::spawn(move || {
                                        let result = extract_thumbnail_cached(&task_path, time)
                                            .map_err(|error| error.to_string());
                                        let _ = sender.send(result);
                                    });
                                    entry.insert(receiver);
                                }
                            }
                        }
                        if let Some(peaks) = self.waveforms.get(&path) {
                            let desired = Vec2::new(110.0, 28.0);
                            let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
                            let painter = ui.painter_at(rect);
                            painter.rect_filled(rect, 8.0, Color32::from_rgb(7, 8, 8));
                            if peaks.len() > 1 {
                                let maximum = peaks.iter().copied().fold(0.001_f64, f64::max);
                                let points = peaks
                                    .iter()
                                    .enumerate()
                                    .map(|(index, peak)| {
                                        Pos2::new(
                                            rect.left()
                                                + rect.width() * index as f32
                                                    / (peaks.len() - 1) as f32,
                                            rect.center().y
                                                - (*peak / maximum) as f32 * rect.height() * 0.42,
                                        )
                                    })
                                    .collect::<Vec<_>>();
                                painter.add(egui::Shape::line(
                                    points,
                                    Stroke::new(1.0_f32, Color32::from_rgb(86, 218, 128)),
                                ));
                            }
                        }
                        if let Some(ref info) = info {
                            let mut details = format!("{:.2}s", info.duration);
                            if let (Some(width), Some(height)) = (info.width, info.height) {
                                details.push_str(&format!(" {width}x{height}"));
                            }
                            if let Some(codec) = &info.video_codec {
                                details.push_str(&format!(" {codec}"));
                            }
                            if let Some(codec) = &info.audio_codec {
                                details.push_str(&format!(" / {codec}"));
                            }
                            if let Some(color_space) = &info.color_space {
                                details.push_str(&format!(" {color_space}"));
                            }
                            if let Some(transfer) = &info.color_transfer
                                && transfer != "bt709"
                            {
                                details.push_str(&format!("/{transfer}"));
                            }
                            ui.label(details);
                        } else if let Some(error) = error {
                            ui.label(format!("probe failed: {error}"));
                            if ui.small_button("relink").clicked() {
                                if let Some(new_path) = rfd::FileDialog::new().pick_file() {
                                    self.execute(Command::RelinkAsset {
                                        old_path: path.clone(),
                                        new_path: new_path.to_string_lossy().into_owned(),
                                    });
                                    self.media_info_errors.remove(&path);
                                }
                            }
                        }
                        let has_proxy = self.project().is_some_and(|project| {
                            project
                                .tracks
                                .iter()
                                .flat_map(|track| track.clips.iter())
                                .any(|clip| {
                                    clip.asset.path == path && clip.asset.proxy_path.is_some()
                                })
                        });
                        if matches!(media_type, AssetType::Video) && !has_proxy {
                            let generating = self.proxy_tasks.contains_key(&path);
                            if ui
                                .small_button(if generating { "proxy..." } else { "proxy" })
                                .clicked()
                                && !generating
                            {
                                self.start_proxy_generation(path.clone());
                            }
                        }
                        if has_proxy {
                            ui.label("proxy ready");
                        }
                        if info.as_ref().is_some_and(|media| media.has_audio()) {
                            if let Some(value) = self.loudness.get(&path) {
                                ui.label(format!("loudness {value:.1} LUFS"));
                            } else {
                                let measuring = self.loudness_tasks.contains_key(&path);
                                if ui
                                    .small_button(if measuring { "measuring" } else { "loudness" })
                                    .clicked()
                                    && !measuring
                                {
                                    let measure_path = path.clone();
                                    let (sender, receiver) = mpsc::channel();
                                    std::thread::spawn(move || {
                                        let result = measure_integrated_loudness(&measure_path)
                                            .map_err(|error| error.to_string());
                                        let _ = sender.send(result);
                                    });
                                    self.loudness_tasks.insert(path.clone(), receiver);
                                }
                            }
                        }
                        if ui.small_button("insert at playhead").clicked() {
                            self.insert_media_asset(path.clone());
                        }
                        if ui.small_button("ripple insert").clicked() {
                            self.ripple_insert_media_asset(path.clone());
                        }
                        if ui.small_button("overwrite").clicked() {
                            self.overwrite_media_asset(path.clone());
                        }
                    });
                }
            });

        egui::SidePanel::right("inspector")
            .default_width(300.0)
            .show(ctx, |ui| {
                ui.heading("Inspector");
                if let Some(project) = self.project().cloned() {
                    let mut canvas_width = project.canvas.width as i32;
                    let mut canvas_height = project.canvas.height as i32;
                    let mut background = project.canvas.background.clone();
                    ui.horizontal_wrapped(|ui| {
                        ui.label("canvas");
                        ui.add(egui::DragValue::new(&mut canvas_width).range(2..=7680));
                        ui.add(egui::DragValue::new(&mut canvas_height).range(2..=4320));
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("background");
                        color_picker(ui, &mut background);
                    });
                    if canvas_width as u32 != project.canvas.width
                        || canvas_height as u32 != project.canvas.height
                        || background != project.canvas.background
                    {
                        self.execute(Command::SetCanvas {
                            width: (canvas_width.max(2) as u32) & !1,
                            height: (canvas_height.max(2) as u32) & !1,
                            background,
                        });
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label("social");
                        for (label, width, height) in [
                            ("16:9", 1920, 1080),
                            ("9:16", 1080, 1920),
                            ("1:1", 1080, 1080),
                            ("4:5", 1080, 1350),
                        ] {
                            if ui.small_button(label).clicked() {
                                self.execute(Command::SetCanvas {
                                    width,
                                    height,
                                    background: project.canvas.background.clone(),
                                });
                            }
                        }
                    });
                    let mut frame_rate = project.frame_rate;
                    if ui
                        .add(egui::DragValue::new(&mut frame_rate).range(1.0..=240.0).speed(0.1))
                        .changed()
                    {
                        self.execute(Command::SetFrameRate { frame_rate });
                    }
                    ui.label(format!(
                        "duration {}",
                        format_timecode(project.duration(), project.frame_rate)
                    ));
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.label("markers");
                        if ui.small_button("add at playhead").clicked() {
                            self.execute(Command::AddMarker {
                                marker: Marker {
                                    id: unique_id("marker"),
                                    name: format!("M{}", project.markers.len() + 1),
                                    time: self.playhead,
                                    color: "#ffcc33".into(),
                                },
                            });
                        }
                        if ui.small_button("detect beats").clicked() {
                            self.detect_audio_beats();
                        }
                        if ui.small_button("cut at beats").clicked() {
                            self.cut_selected_clip_at_beats();
                        }
                    });
                    let mut remove_marker = None;
                    let mut seek_marker = None;
                    for marker in project.markers.iter().take(12) {
                        ui.horizontal_wrapped(|ui| {
                            if ui.small_button("x").clicked() {
                                remove_marker = Some(marker.id.clone());
                            }
                            if ui.small_button("go").clicked() {
                                seek_marker = Some(marker.time);
                            }
                            ui.label(format!("{} {:.3}s", marker.name, marker.time));
                        });
                    }
                    if let Some(time) = seek_marker {
                        self.playhead = time;
                        self.preview_time = -1.0;
                    }
                    if let Some(marker_id) = remove_marker {
                        self.execute(Command::RemoveMarker { marker_id });
                    }
                    ui.separator();
                    if let Some(selected) = self.selected_clip.clone() {
                        if let Some((track, clip)) = project.find_clip(&selected) {
                            let mut clip_name = clip.name.clone();
                            ui.horizontal_wrapped(|ui| {
                                ui.label("clip");
                                if ui.text_edit_singleline(&mut clip_name).changed() {
                                    self.execute(Command::RenameClip {
                                        clip_id: selected.clone(),
                                        name: clip_name.clone(),
                                    });
                                }
                            });
                            let mut track_name = track.name.clone();
                            ui.horizontal_wrapped(|ui| {
                                ui.label("track");
                                if ui.text_edit_singleline(&mut track_name).changed() {
                                    self.execute(Command::RenameTrack {
                                        track_id: track.id.clone(),
                                        name: track_name.clone(),
                                    });
                                }
                            });
                            if ui.small_button("close gap at playhead").clicked() {
                                self.execute(Command::CloseGap {
                                    track_id: track.id.clone(),
                                    at: self.playhead,
                                });
                            }
                            let mut track_height = track.height;
                            if ui
                                .add(egui::Slider::new(&mut track_height, 28.0..=160.0).text("track height"))
                                .changed()
                            {
                                self.execute(Command::SetTrackHeight {
                                    track_id: track.id.clone(),
                                    height: track_height,
                                });
                            }
                            if ui.small_button("duplicate track").clicked() {
                                self.execute(Command::DuplicateTrack {
                                    track_id: track.id.clone(),
                                    new_track_id: unique_id("track"),
                                });
                            }
                            ui.label(format!(
                                "time {:.3}–{:.3}s",
                                clip.timeline_start,
                                clip.end()
                            ));
                            ui.horizontal_wrapped(|ui| {
                                ui.label("color");
                                if ui.small_button("none").clicked() {
                                    self.execute(Command::SetClipColor {
                                        clip_id: selected.clone(),
                                        color: None,
                                    });
                                }
                                for color in ["blue", "green", "yellow", "orange", "red", "purple"] {
                                    if ui.small_button(color).clicked() {
                                        self.execute(Command::SetClipColor {
                                            clip_id: selected.clone(),
                                            color: Some(color.into()),
                                        });
                                    }
                                }
                            });
                            if clip.asset.media_type == AssetType::Compound {
                                ui.horizontal_wrapped(|ui| {
                                    if ui.small_button("edit compound").clicked() {
                                        self.open_compound_clip(clip);
                                    }
                                    ui.label("nested project");
                                });
                            } else {
                                ui.horizontal_wrapped(|ui| {
                                    if ui.small_button("copy attrs").clicked() {
                                        self.copy_selected_attributes();
                                    }
                                    if ui.small_button("paste attrs").clicked() {
                                        self.paste_attributes_to_selection();
                                    }
                                });
                                ui.horizontal_wrapped(|ui| {
                                    if ui.small_button("make compound").clicked() {
                                        self.compound_selected_clip();
                                    }
                                    if ui.small_button("freeze frame").clicked() {
                                        self.freeze_selected_frame();
                                    }
                                    if ui.small_button("scene split").clicked() {
                                        self.auto_split_selected_at_scenes();
                                    }
                                    ui.add(
                                        egui::DragValue::new(&mut self.scene_threshold)
                                            .range(0.05..=0.9)
                                            .speed(0.01)
                                            .prefix("scene "),
                                    );
                                    if ui.small_button("detach audio").clicked() {
                                        self.detach_selected_audio();
                                    }
                                    if ui.small_button("normalize").clicked() {
                                        self.normalize_selected_audio();
                                    }
                                    if ui.small_button("auto color").clicked() {
                                        self.auto_white_balance_selected();
                                    }
                                    if ui.small_button("cut silence").clicked() {
                                        self.cut_silence_selected();
                                    }
                                    if ui.small_button("sync audio").clicked() {
                                        self.synchronize_audio_selected();
                                    }
                                    ui.add(
                                        egui::DragValue::new(&mut self.silence_threshold_db)
                                            .range(-60.0..=-15.0)
                                            .speed(0.5)
                                            .prefix("silence dB "),
                                    );
                                    ui.add(
                                        egui::DragValue::new(&mut self.silence_min_duration)
                                            .range(0.1..=3.0)
                                            .speed(0.05)
                                            .prefix("min "),
                                    );
                                    if ui.small_button("motion track").clicked() {
                                        self.start_motion_tracking();
                                    }
                                    if ui.small_button("planar track").clicked() {
                                        self.start_planar_tracking();
                                    }
                                    if ui.small_button("face track").clicked() {
                                        self.start_face_tracking();
                                    }
                                    if ui.small_button("face blur").clicked() {
                                        self.start_face_blur_tracking();
                                    }
                                    ui.checkbox(&mut self.motion_track_mask, "mask");
                                    ui.checkbox(&mut self.motion_position_only, "reframe x/y");
                                    ui.label("plane");
                                    ui.add(
                                        egui::DragValue::new(&mut self.planar_width)
                                            .speed(0.01)
                                            .range(0.08..=0.9)
                                            .prefix("w "),
                                    );
                                    ui.add(
                                        egui::DragValue::new(&mut self.planar_height)
                                            .speed(0.01)
                                            .range(0.08..=0.9)
                                            .prefix("h "),
                                    );
                                    if ui.small_button("speech").clicked() {
                                        self.start_text_to_speech();
                                    }
                                    for (label, variant) in [
                                        ("zoom in", "in"),
                                        ("zoom out", "out"),
                                        ("pan right", "right"),
                                        ("pan up", "up"),
                                    ] {
                                        if ui.small_button(label).clicked() {
                                            self.apply_ken_burns(variant);
                                        }
                                    }
                                });
                            }
                            let mut transform = clip.transform.clone();
                            let original_transform = transform.clone();
                            ui.horizontal_wrapped(|ui| {
                                ui.label("x");
                                ui.add(egui::DragValue::new(&mut transform.x).speed(1.0));
                                ui.label("y");
                                ui.add(egui::DragValue::new(&mut transform.y).speed(1.0));
                            });
                            ui.add(
                                egui::Slider::new(&mut transform.scale_x, 0.05..=4.0)
                                    .text("scale x"),
                            );
                            ui.add(
                                egui::Slider::new(&mut transform.scale_y, 0.05..=4.0)
                                    .text("scale y"),
                            );
                            ui.horizontal_wrapped(|ui| {
                                ui.label("anchor");
                                ui.add(egui::DragValue::new(&mut transform.anchor_x).speed(0.01));
                                ui.add(egui::DragValue::new(&mut transform.anchor_y).speed(0.01));
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.checkbox(&mut transform.flip_horizontal, "flip h");
                                ui.checkbox(&mut transform.flip_vertical, "flip v");
                            });
                            ui.add(
                                egui::Slider::new(&mut transform.rotation_degrees, -180.0..=180.0)
                                    .text("rotation"),
                            );
                            ui.horizontal_wrapped(|ui| {
                                ui.label("pip");
                                for (label, x_factor, y_factor, scale) in [
                                    ("tl", -1.0, -1.0, 0.25),
                                    ("tr", 1.0, -1.0, 0.25),
                                    ("bl", -1.0, 1.0, 0.25),
                                    ("br", 1.0, 1.0, 0.25),
                                    ("center", 0.0, 0.0, 0.5),
                                    ("full", 0.0, 0.0, 1.0),
                                ] {
                                    if ui.small_button(label).clicked() {
                                        transform.x =
                                            x_factor * project.canvas.width as f64 / 4.0;
                                        transform.y =
                                            y_factor * project.canvas.height as f64 / 4.0;
                                        transform.scale_x = scale;
                                        transform.scale_y = scale;
                                    }
                                }
                            });
                            let mut blend_mode = clip.blend_mode;
                            egui::ComboBox::from_label("blend mode")
                                .selected_text(blend_mode_label(blend_mode))
                                .show_ui(ui, |ui| {
                                    for mode in [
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
                                    ] {
                                        ui.selectable_value(
                                            &mut blend_mode,
                                            mode,
                                            blend_mode_label(mode),
                                        );
                                    }
                                });
                            if blend_mode != clip.blend_mode {
                                self.execute(Command::SetBlendMode {
                                    clip_id: selected.clone(),
                                    blend_mode,
                                });
                            }
                            if transform != original_transform {
                                self.execute(Command::SetTransform {
                                    clip_id: selected.clone(),
                                    transform,
                                });
                            }
                            let mut crop = clip.crop.clone();
                            let original_crop = crop.clone();
                            ui.label("crop edges");
                            ui.add(egui::Slider::new(&mut crop.left, 0.0..=0.45).text("left"));
                            ui.add(egui::Slider::new(&mut crop.right, 0.0..=0.45).text("right"));
                            ui.add(egui::Slider::new(&mut crop.top, 0.0..=0.45).text("top"));
                            ui.add(egui::Slider::new(&mut crop.bottom, 0.0..=0.45).text("bottom"));
                            if crop != original_crop {
                                self.execute(Command::SetCrop {
                                    clip_id: selected.clone(),
                                    crop,
                                });
                            }

                            ui.separator();
                            ui.label("mask");
                            let mut mask = clip.mask.clone();
                            let original_mask = mask.clone();
                            let mut remapped_mask_keyframes = None;
                            ui.horizontal_wrapped(|ui| {
                                if ui.small_button("none").clicked() {
                                    mask = None;
                                }
                                if ui.small_button("rectangle").clicked() {
                                    mask = Some(Mask {
                                        kind: MaskKind::Rectangle,
                                        ..Mask::default()
                                    });
                                }
                                if ui.small_button("linear").clicked() {
                                    mask = Some(Mask {
                                        kind: MaskKind::Linear,
                                        feather: 0.15,
                                        ..Mask::default()
                                    });
                                }
                                if ui.small_button("mirror").clicked() {
                                    mask = Some(Mask {
                                        kind: MaskKind::Mirror,
                                        x: 0.2,
                                        width: 0.6,
                                        feather: 0.15,
                                        ..Mask::default()
                                    });
                                }
                                if ui.small_button("ellipse").clicked() {
                                    mask = Some(Mask {
                                        kind: MaskKind::Ellipse,
                                        ..Mask::default()
                                    });
                                }
                                if ui.small_button("rounded").clicked() {
                                    mask = Some(Mask {
                                        kind: MaskKind::Rounded,
                                        feather: 0.08,
                                        ..Mask::default()
                                    });
                                }
                                if ui.small_button("star").clicked() {
                                    mask = Some(Mask {
                                        kind: MaskKind::Star,
                                        feather: 0.04,
                                        ..Mask::default()
                                    });
                                }
                                if ui.small_button("polygon").clicked() {
                                    mask = Some(Mask {
                                        kind: MaskKind::Polygon,
                                        x: 0.2,
                                        y: 0.2,
                                        width: 0.6,
                                        height: 0.6,
                                        points: vec![[0.2, 0.2], [0.8, 0.3], [0.5, 0.8]],
                                        ..Mask::default()
                                    });
                                }
                            });
                            if let Some(value) = &mut mask {
                                ui.add(egui::Slider::new(&mut value.x, 0.0..=1.0).text("x"));
                                ui.add(egui::Slider::new(&mut value.y, 0.0..=1.0).text("y"));
                                let max_width = (1.0 - value.x).max(0.01);
                                let max_height = (1.0 - value.y).max(0.01);
                                value.width = value.width.clamp(0.01, max_width);
                                value.height = value.height.clamp(0.01, max_height);
                                ui.add(
                                    egui::Slider::new(&mut value.width, 0.01..=max_width)
                                        .text("width"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut value.height, 0.01..=max_height)
                                        .text("height"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut value.feather, 0.0..=0.5)
                                        .text("feather"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut value.rotation_degrees, -180.0..=180.0)
                                        .text("rotation"),
                                );
                                ui.checkbox(&mut value.invert, "invert");
                                if value.kind == MaskKind::Polygon {
                                    ui.label("polygon points");
                                    let mut remove_point = None;
                                    let mut insert_after = None;
                                    let point_count = value.points.len();
                                    for (index, point) in value.points.iter_mut().enumerate() {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(format!("p{}", index + 1));
                                            ui.add(
                                                egui::DragValue::new(&mut point[0])
                                                    .range(0.0..=1.0)
                                                    .speed(0.005),
                                            );
                                            ui.add(
                                                egui::DragValue::new(&mut point[1])
                                                    .range(0.0..=1.0)
                                                    .speed(0.005),
                                            );
                                            if ui.small_button("key").clicked() {
                                                let local_time = (self.playhead
                                                    - clip.timeline_start)
                                                    .clamp(0.0, clip.duration);
                                                let mut keyframes = clip.keyframes.clone();
                                                upsert_keyframe(
                                                    &mut keyframes,
                                                    &format!("mask.point.{index}.x"),
                                                    local_time,
                                                    point[0],
                                                );
                                                upsert_keyframe(
                                                    &mut keyframes,
                                                    &format!("mask.point.{index}.y"),
                                                    local_time,
                                                    point[1],
                                                );
                                                self.execute(Command::SetKeyframes {
                                                    clip_id: selected.clone(),
                                                    keyframes,
                                                });
                                            }
                                            if point_count < 12
                                                && ui.small_button("+").clicked()
                                            {
                                                insert_after = Some(index);
                                            }
                                            if point_count > 3
                                                && ui.small_button("x").clicked()
                                            {
                                                remove_point = Some(index);
                                            }
                                        });
                                    }
                                    if let Some(index) = insert_after {
                                        value.points.insert(index + 1, [0.5, 0.5]);
                                        remapped_mask_keyframes = Some(
                                            remap_polygon_point_keyframes_after_insertion(
                                                &clip.keyframes,
                                                index + 1,
                                            ),
                                        );
                                    }
                                    if let Some(index) = remove_point {
                                        value.points.remove(index);
                                        remapped_mask_keyframes = Some(
                                            remap_polygon_point_keyframes_after_removal(
                                                &clip.keyframes,
                                                index,
                                            ),
                                        );
                                    }
                                    if value.points.len() < 12 && ui.small_button("add point").clicked() {
                                        value.points.push([0.5, 0.5]);
                                    }
                                }
                            }
                            if mask != original_mask {
                                if let Some(keyframes) = remapped_mask_keyframes {
                                    self.execute(Command::Batch {
                                        commands: vec![
                                            Command::SetMask {
                                                clip_id: selected.clone(),
                                                mask,
                                            },
                                            Command::SetKeyframes {
                                                clip_id: selected.clone(),
                                                keyframes,
                                            },
                                        ],
                                    });
                                } else {
                                    self.execute(Command::SetMask {
                                        clip_id: selected.clone(),
                                        mask,
                                    });
                                }
                            }

                            ui.separator();
                            ui.label("transition out");
                            let ordered = track.ordered_clips();
                            let clip_index =
                                ordered.iter().position(|candidate| candidate.id == clip.id);
                            let adjacent_next =
                                clip_index.and_then(|index| ordered.get(index + 1)).filter(
                                    |next| (clip.end() - next.timeline_start).abs() <= 0.000_001,
                                );
                            if let Some(next) = adjacent_next {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("roll");
                                    for (label, direction) in [("-1f", -1.0), ("+1f", 1.0)] {
                                        if ui.small_button(label).clicked() {
                                            self.execute(Command::RollEdit {
                                                clip_id: selected.clone(),
                                                delta: direction / project.frame_rate.max(1.0),
                                            });
                                        }
                                    }
                                });
                                if let Some(index) = clip_index {
                                    let previous_adjacent = index
                                        .checked_sub(1)
                                        .and_then(|previous| ordered.get(previous))
                                        .is_some_and(|previous| {
                                            (previous.end() - clip.timeline_start).abs() <= 0.000_001
                                        });
                                    let next_adjacent = (clip.end() - next.timeline_start).abs()
                                        <= 0.000_001;
                                    if previous_adjacent && next_adjacent {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label("slide");
                                            for (label, direction) in [("-1f", -1.0), ("+1f", 1.0)] {
                                                if ui.small_button(label).clicked() {
                                                    self.execute(Command::SlideEdit {
                                                        clip_id: selected.clone(),
                                                        delta: direction
                                                            / project.frame_rate.max(1.0),
                                                    });
                                                }
                                            }
                                        });
                                    }
                                }
                                let mut transition = clip.transition_out.clone();
                                let original_transition = transition.clone();
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("transition search");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.transition_search)
                                            .hint_text("fade, wipe, slide...")
                                            .desired_width(135.0),
                                    );
                                    if ui.small_button("clear").clicked() {
                                        self.transition_search.clear();
                                    }
                                });
                                ui.horizontal_wrapped(|ui| {
                                    if ui.small_button("none").clicked() {
                                        transition = None;
                                    }
                                    let transition_query =
                                        self.transition_search.trim().to_ascii_lowercase();
                                    for kind in [
                                        TransitionKind::FadeBlack,
                                        TransitionKind::FadeWhite,
                                        TransitionKind::Dissolve,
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
                                    .into_iter()
                                    .filter(|kind| {
                                        transition_query.is_empty()
                                            || transition_kind_label(*kind)
                                                .to_ascii_lowercase()
                                                .contains(&transition_query)
                                    })
                                {
                                    if ui
                                        .small_button(transition_kind_label(kind))
                                        .clicked()
                                    {
                                        transition = Some(Transition {
                                                id: unique_id("transition"),
                                                kind,
                                                duration: 0.5,
                                                alignment: rustcut::model::TransitionAlignment::Center,
                                            });
                                        }
                                    }
                                });
                                if let Some(value) = &mut transition {
                                    let max_duration = clip.duration.min(next.duration).max(0.01);
                                    ui.add(
                                        egui::Slider::new(&mut value.duration, 0.01..=max_duration)
                                            .text("duration"),
                                    );
                                    egui::ComboBox::from_label("alignment")
                                        .selected_text(match value.alignment {
                                            rustcut::model::TransitionAlignment::Center => "center",
                                            rustcut::model::TransitionAlignment::Start => "start",
                                            rustcut::model::TransitionAlignment::End => "end",
                                        })
                                        .show_ui(ui, |ui| {
                                            for alignment in [
                                                rustcut::model::TransitionAlignment::Center,
                                                rustcut::model::TransitionAlignment::Start,
                                                rustcut::model::TransitionAlignment::End,
                                            ] {
                                                ui.selectable_value(
                                                    &mut value.alignment,
                                                    alignment,
                                                    match alignment {
                                                        rustcut::model::TransitionAlignment::Center => "center",
                                                        rustcut::model::TransitionAlignment::Start => "start",
                                                        rustcut::model::TransitionAlignment::End => "end",
                                                    },
                                                );
                                            }
                                        });
                                }
                                if transition != original_transition {
                                    self.execute(Command::SetTransitionOut {
                                        clip_id: selected.clone(),
                                        transition,
                                    });
                                }
                            } else {
                                ui.label("requires an adjacent following clip");
                            }

                            ui.horizontal_wrapped(|ui| {
                                ui.label("slip");
                                for (label, direction) in [("-1f", -1.0), ("+1f", 1.0)] {
                                    if ui.small_button(label).clicked() {
                                        self.execute(Command::SlipClip {
                                            clip_id: selected.clone(),
                                            source_delta: direction / project.frame_rate.max(1.0),
                                        });
                                    }
                                }
                            });
                            let mut enabled = clip.enabled;
                            if ui.checkbox(&mut enabled, "enabled").changed() {
                                self.execute(Command::SetClipEnabled {
                                    clip_id: selected.clone(),
                                    enabled,
                                });
                            }
                            let mut opacity = clip.opacity;
                            if ui
                                .add(egui::Slider::new(&mut opacity, 0.0..=1.0).text("opacity"))
                                .changed()
                            {
                                self.execute(Command::SetOpacity {
                                    clip_id: selected.clone(),
                                    opacity,
                                });
                            }
                            let mut speed = clip.speed;
                            if ui
                                .add(egui::Slider::new(&mut speed, 0.1..=4.0).text("speed"))
                                .changed()
                            {
                                if self.speed_rate_stretch {
                                    self.execute(Command::SetSpeedPreserveSource {
                                        clip_id: selected.clone(),
                                        speed,
                                    });
                                } else {
                                    self.execute(Command::SetSpeed {
                                        clip_id: selected.clone(),
                                        speed,
                                    });
                                }
                            }
                            ui.horizontal_wrapped(|ui| {
                                for preset in [0.25, 0.5, 1.0, 2.0, 4.0] {
                                    if ui.small_button(format!("{preset}x")).clicked() {
                                        if self.speed_rate_stretch {
                                            self.execute(Command::SetSpeedPreserveSource {
                                                clip_id: selected.clone(),
                                                speed: preset,
                                            });
                                        } else {
                                            self.execute(Command::SetSpeed {
                                                clip_id: selected.clone(),
                                                speed: preset,
                                            });
                                        }
                                    }
                                }
                            });
                            ui.checkbox(&mut self.speed_rate_stretch, "rate stretch duration");
                            let mut fit_mode = clip.fit_mode;
                            egui::ComboBox::from_label("canvas fit")
                                .selected_text(match fit_mode {
                                    FitMode::Fit => "fit",
                                    FitMode::Fill => "fill",
                                    FitMode::Stretch => "stretch",
                                    FitMode::BlurFill => "blur fill",
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut fit_mode, FitMode::Fit, "fit");
                                    ui.selectable_value(&mut fit_mode, FitMode::Fill, "fill");
                                    ui.selectable_value(&mut fit_mode, FitMode::Stretch, "stretch");
                                    ui.selectable_value(&mut fit_mode, FitMode::BlurFill, "blur fill");
                                });
                            if fit_mode != clip.fit_mode {
                                self.execute(Command::SetFitMode {
                                    clip_id: selected.clone(),
                                    fit_mode,
                                });
                            }
                            let mut reverse = clip.reverse;
                            if ui.checkbox(&mut reverse, "reverse").changed() {
                                self.execute(Command::SetReverse {
                                    clip_id: selected.clone(),
                                    reverse,
                                });
                            }
                            let mut loop_source = clip.loop_source;
                            if ui
                                .checkbox(&mut loop_source, "loop source")
                                .on_hover_text("repeat the source media when the clip outlasts it")
                                .changed()
                            {
                                self.execute(Command::SetLoopSource {
                                    clip_id: selected.clone(),
                                    loop_source,
                                });
                            }
                            ui.horizontal_wrapped(|ui| {
                                for (label, preset) in [
                                    ("in", rustcut::commands::ClipAnimationPreset::FadeIn),
                                    ("out", rustcut::commands::ClipAnimationPreset::FadeOut),
                                    ("zoom+", rustcut::commands::ClipAnimationPreset::ZoomIn),
                                    ("zoom-", rustcut::commands::ClipAnimationPreset::ZoomOut),
                                    ("sl<", rustcut::commands::ClipAnimationPreset::SlideInLeft),
                                    ("sl>", rustcut::commands::ClipAnimationPreset::SlideOutRight),
                                ] {
                                    if ui
                                        .small_button(label)
                                        .on_hover_text("apply entrance/exit animation as editable keyframes")
                                        .clicked()
                                    {
                                        self.execute(Command::ApplyClipAnimation {
                                            clip_id: selected.clone(),
                                            preset,
                                        });
                                    }
                                }
                            });
                            let mut optical_flow = clip.optical_flow;
                            if ui
                                .checkbox(&mut optical_flow, "smooth slow motion")
                                .on_hover_text("optical-flow interpolation for speed below 1x")
                                .changed()
                            {
                                self.execute(Command::SetOpticalFlow {
                                    clip_id: selected.clone(),
                                    optical_flow,
                                });
                            }
                            let mut volume = clip.volume;
                            if ui
                                .add(egui::Slider::new(&mut volume, 0.0..=2.0).text("volume"))
                                .changed()
                            {
                                self.execute(Command::SetVolume {
                                    clip_id: selected.clone(),
                                    volume,
                                });
                            }
                            let mut pan = clip.pan;
                            if ui
                                .add(egui::Slider::new(&mut pan, -1.0..=1.0).text("pan"))
                                .changed()
                            {
                                self.execute(Command::SetPan {
                                    clip_id: selected.clone(),
                                    pan,
                                });
                            }
                            ui.separator();
                            ui.horizontal_wrapped(|ui| {
                                ui.label("effects");
                                if ui.small_button("copy").clicked() {
                                    self.effects_clipboard = clip.effects.clone();
                                    self.status = format!("copied {} effects", clip.effects.len());
                                }
                                if ui.small_button("paste").clicked()
                                    && !self.effects_clipboard.is_empty()
                                {
                                    self.execute(Command::SetEffects {
                                        clip_id: selected.clone(),
                                        effects: self.effects_clipboard.clone(),
                                    });
                                }
                                if ui.small_button("save preset").clicked() {
                                    if let Some(path) = rfd::FileDialog::new()
                                        .add_filter("effect preset", &["json"])
                                        .set_file_name("effects.json")
                                        .save_file()
                                    {
                                        match serde_json::to_string_pretty(&clip.effects)
                                            .map_err(|error| error.to_string())
                                            .and_then(|json| {
                                                std::fs::write(&path, json)
                                                    .map_err(|error| error.to_string())
                                            })
                                        {
                                            Ok(()) => self.status = "effect preset saved".into(),
                                            Err(error) => {
                                                self.status = format!("preset save failed: {error}")
                                            }
                                        }
                                    }
                                }
                                if ui.small_button("load preset").clicked() {
                                    if let Some(path) = rfd::FileDialog::new()
                                        .add_filter("effect preset", &["json"])
                                        .pick_file()
                                    {
                                        match std::fs::read_to_string(&path)
                                            .map_err(|error| error.to_string())
                                            .and_then(|json| {
                                                serde_json::from_str::<Vec<Effect>>(&json)
                                                    .map_err(|error| error.to_string())
                                            })
                                        {
                                            Ok(effects) => self.execute(Command::SetEffects {
                                                clip_id: selected.clone(),
                                                effects,
                                            }),
                                            Err(error) => {
                                                self.status = format!("preset load failed: {error}")
                                            }
                                        }
                                    }
                                }
                            });
                            let mut effects = clip.effects.clone();
                            let original_effects = effects.clone();
                            let mut remove_effect = None;
                            let mut move_effect = None;
                            let effect_count = effects.len();
                            for (effect_index, effect) in effects.iter_mut().enumerate() {
                                ui.horizontal_wrapped(|ui| {
                                    ui.checkbox(&mut effect.enabled, effect_label(&effect.kind));
                                    if effect_index > 0 && ui.small_button("up").clicked() {
                                        move_effect = Some((effect_index, effect_index - 1));
                                    }
                                    if effect_index + 1 < effect_count
                                        && ui.small_button("down").clicked()
                                    {
                                        move_effect = Some((effect_index, effect_index + 1));
                                    }
                                    if ui.small_button("remove").clicked() {
                                        remove_effect = Some(effect_index);
                                    }
                                });
                                match effect.kind {
                                    EffectKind::Brightness => {
                                        let mut amount = effect_amount(effect, "amount", 0.0);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut amount, -1.0..=1.0)
                                                    .text("amount"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({"amount": amount});
                                        }
                                    }
                                    EffectKind::Contrast | EffectKind::Saturation | EffectKind::Gamma => {
                                        let mut amount = effect_amount(effect, "amount", 1.0);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut amount, 0.0..=3.0)
                                                    .text("amount"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({"amount": amount});
                                        }
                                    }
                                    EffectKind::Temperature => {
                                        let mut kelvin = effect_amount(effect, "kelvin", 6500.0);
                                        let mut mix = effect_amount(effect, "mix", 1.0);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut kelvin, 1000.0..=12000.0)
                                                    .text("kelvin"),
                                            )
                                            .changed()
                                        {
                                            effect.params["kelvin"] = json!(kelvin);
                                        }
                                        if ui
                                            .add(egui::Slider::new(&mut mix, 0.0..=1.0).text("mix"))
                                            .changed()
                                        {
                                            effect.params["mix"] = json!(mix);
                                        }
                                    }
                                    EffectKind::Tint => {
                                        let mut color = effect_string(effect, "color", "#ffffff");
                                        ui.horizontal_wrapped(|ui| {
                                            color_picker(ui, &mut color);
                                        });
                                        if color != effect_string(effect, "color", "#ffffff") {
                                            effect.params = json!({"color": color});
                                        }
                                    }
                                    EffectKind::ChromaticAberration => {
                                        for (key, label) in [("horizontal", "horizontal px"), ("vertical", "vertical px")] {
                                            let mut value = effect_amount(effect, key, if key == "horizontal" { 2.0 } else { 0.0 });
                                            if ui
                                                .add(egui::Slider::new(&mut value, -32.0..=32.0).text(label))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::Mirror => {
                                        let mut mode = effect_string(effect, "mode", "horizontal");
                                        egui::ComboBox::from_label("mirror mode")
                                            .selected_text(&mode)
                                            .show_ui(ui, |ui| {
                                                for value in ["horizontal", "vertical", "both"] {
                                                    ui.selectable_value(&mut mode, value.to_string(), value);
                                                }
                                            });
                                        if mode != effect_string(effect, "mode", "horizontal") {
                                            effect.params = json!({"mode": mode});
                                        }
                                    }
                                    EffectKind::LensDistortion => {
                                        for key in ["k1", "k2"] {
                                            let mut value = effect_amount(effect, key, 0.0);
                                            if ui
                                                .add(egui::Slider::new(&mut value, -1.0..=1.0).text(key))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::SkinSmooth => {
                                        for (key, range, default) in [
                                            ("radius", 0.1..=5.0, 1.6),
                                            ("strength", -1.0..=1.0, 0.65),
                                            ("threshold", -30.0..=30.0, 8.0),
                                        ] {
                                            let mut value = effect_amount(effect, key, default);
                                            if ui
                                                .add(egui::Slider::new(&mut value, range).text(key))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::Amplify => {
                                        for (key, range, default) in [
                                            ("radius", 1.0..=8.0, 2.0),
                                            ("factor", 0.0..=16.0, 2.0),
                                        ] {
                                            let mut value = effect_amount(effect, key, default);
                                            if ui
                                                .add(egui::Slider::new(&mut value, range).text(key))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::EdgeDetect => {
                                        for (key, label, default) in [("low", "low threshold", 0.1), ("high", "high threshold", 0.4)] {
                                            let mut value = effect_amount(effect, key, default);
                                            if ui
                                                .add(egui::Slider::new(&mut value, 0.01..=1.0).text(label))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::Posterize => {
                                        let mut colors = effect_amount(effect, "colors", 8.0);
                                        if ui
                                            .add(egui::Slider::new(&mut colors, 2.0..=32.0).text("colors"))
                                            .changed()
                                        {
                                            effect.params = json!({"colors": colors.round()});
                                        }
                                    }
                                    EffectKind::CornerPin => {
                                        for (corner, x_key, y_key) in [
                                            ("top left", "x0", "y0"),
                                            ("top right", "x1", "y1"),
                                            ("bottom left", "x2", "y2"),
                                            ("bottom right", "x3", "y3"),
                                        ] {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label(corner);
                                                let default_x = if x_key == "x0" || x_key == "x2" { 0.0 } else { 1.0 };
                                                let default_y = if y_key == "y0" || y_key == "y1" { 0.0 } else { 1.0 };
                                                let mut x = effect_amount(effect, x_key, default_x);
                                                let mut y = effect_amount(effect, y_key, default_y);
                                                if ui.add(egui::DragValue::new(&mut x).speed(0.005).prefix("x ")).changed() {
                                                    effect.params[x_key] = json!(x);
                                                }
                                                if ui.add(egui::DragValue::new(&mut y).speed(0.005).prefix("y ")).changed() {
                                                    effect.params[y_key] = json!(y);
                                                }
                                            });
                                        }
                                    }
                                    EffectKind::SelectiveColor => {
                                        let mut range = effect_string(effect, "range", "reds");
                                        egui::ComboBox::from_label("color range")
                                            .selected_text(&range)
                                            .show_ui(ui, |ui| {
                                                for value in [
                                                    "reds", "yellows", "greens", "cyans", "blues",
                                                    "magentas", "whites", "neutrals", "blacks",
                                                ] {
                                                    ui.selectable_value(&mut range, value.into(), value);
                                                }
                                            });
                                        if range != effect_string(effect, "range", "reds") {
                                            effect.params["range"] = json!(range);
                                        }
                                        for (key, label) in [
                                            ("cyan", "cyan/red"),
                                            ("magenta", "magenta/green"),
                                            ("yellow", "yellow/blue"),
                                            ("black", "black/white"),
                                        ] {
                                            let mut value = effect_amount(effect, key, 0.0);
                                            if ui
                                                .add(egui::Slider::new(&mut value, -1.0..=1.0).text(label))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::Blur => {
                                        let mut sigma = effect_amount(effect, "sigma", 2.0);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut sigma, 0.1..=30.0)
                                                    .text("sigma"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({"sigma": sigma});
                                        }
                                    }
                                    EffectKind::Sharpen => {
                                        let mut amount = effect_amount(effect, "amount", 1.0);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut amount, 0.0..=3.0)
                                                    .text("amount"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({"amount": amount});
                                        }
                                    }
                                    EffectKind::ChromaKey => {
                                        let mut color = effect_string(effect, "color", "green");
                                        if ui
                                            .add(
                                                egui::TextEdit::singleline(&mut color)
                                                    .desired_width(90.0),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({
                                                "color": color,
                                                "similarity": effect_amount(effect, "similarity", 0.3),
                                                "blend": effect_amount(effect, "blend", 0.1),
                                                "spill": effect_amount(effect, "spill", 0.5),
                                            });
                                        }
                                        let mut similarity = effect_amount(effect, "similarity", 0.3);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut similarity, 0.01..=1.0)
                                                    .text("similarity"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({
                                                "color": effect_string(effect, "color", "green"),
                                                "similarity": similarity,
                                                "blend": effect_amount(effect, "blend", 0.1),
                                                "spill": effect_amount(effect, "spill", 0.5),
                                            });
                                        }
                                        let mut blend = effect_amount(effect, "blend", 0.1);
                                        if ui
                                            .add(egui::Slider::new(&mut blend, 0.0..=1.0).text("blend"))
                                            .changed()
                                        {
                                            effect.params = json!({
                                                "color": effect_string(effect, "color", "green"),
                                                "similarity": effect_amount(effect, "similarity", 0.3),
                                                "blend": blend,
                                                "spill": effect_amount(effect, "spill", 0.5),
                                            });
                                        }
                                        let mut spill = effect_amount(effect, "spill", 0.5);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut spill, 0.0..=1.0)
                                                    .text("spill suppression"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({
                                                "color": effect_string(effect, "color", "green"),
                                                "similarity": effect_amount(effect, "similarity", 0.3),
                                                "blend": effect_amount(effect, "blend", 0.1),
                                                "spill": spill,
                                            });
                                        }
                                    }
                                    EffectKind::HueRotate => {
                                        let mut degrees = effect_amount(effect, "degrees", 90.0);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut degrees, -180.0..=180.0)
                                                    .text("degrees"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({"degrees": degrees});
                                        }
                                    }
                                    EffectKind::Vignette => {
                                        let mut angle = effect_amount(effect, "angle", 0.7);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut angle, 0.0..=1.57)
                                                    .text("angle"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({"angle": angle});
                                        }
                                    }
                                    EffectKind::Noise => {
                                        let mut strength = effect_amount(effect, "strength", 10.0);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut strength, 0.0..=100.0)
                                                    .text("strength"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({"strength": strength});
                                        }
                                    }
                                    EffectKind::Pixelate => {
                                        let mut size = effect_amount(effect, "size", 8.0);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut size, 1.0..=64.0)
                                                    .text("size"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({"size": size});
                                        }
                                    }
                                    EffectKind::Stabilize => {
                                        let mut range = effect_amount(effect, "range", 16.0);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut range, 4.0..=64.0)
                                                    .text("search range"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({"range": range});
                                        }
                                    }
                                    EffectKind::MotionBlur => {
                                        let mut frames = effect_amount(effect, "frames", 3.0);
                                        if ui
                                            .add(egui::Slider::new(&mut frames, 2.0..=16.0).text("frames"))
                                            .changed()
                                        {
                                            effect.params = json!({"frames": frames.round()});
                                        }
                                    }
                                    EffectKind::Lut => {
                                        let mut path = effect_string(effect, "path", "");
                                        if ui
                                            .add(
                                                egui::TextEdit::singleline(&mut path)
                                                    .desired_width(130.0),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({"path": path});
                                        }
                                        if ui.small_button("browse").clicked() {
                                            if let Some(picked) = rfd::FileDialog::new()
                                                .add_filter("LUT", &["cube", "3dl", "dat"])
                                                .pick_file()
                                            {
                                                effect.params = json!({"path": picked.to_string_lossy()});
                                            }
                                        }
                                    }
                                    EffectKind::ColorBalance => {
                                        let mut tone = effect_string(effect, "tone", "midtones");
                                        egui::ComboBox::from_label("tone range")
                                            .selected_text(&tone)
                                            .show_ui(ui, |ui| {
                                                for value in ["shadows", "midtones", "highlights"] {
                                                    ui.selectable_value(&mut tone, value.into(), value);
                                                }
                                            });
                                        if tone != effect_string(effect, "tone", "midtones") {
                                            effect.params["tone"] = json!(tone);
                                        }
                                        for (key, label) in [
                                            ("red", "red/cyan"),
                                            ("green", "green/magenta"),
                                            ("blue", "blue/yellow"),
                                        ] {
                                            let mut value = effect_amount(effect, key, 0.0);
                                            if ui
                                                .add(
                                                    egui::Slider::new(&mut value, -1.0..=1.0)
                                                        .text(label),
                                                )
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::Curves => {
                                        for (key, label) in [
                                            ("shadows", "shadows"),
                                            ("midtones", "midtones"),
                                            ("highlights", "highlights"),
                                        ] {
                                            let mut value = effect_amount(effect, key, 0.0);
                                            if ui
                                                .add(
                                                    egui::Slider::new(&mut value, -1.0..=1.0)
                                                        .text(label),
                                                )
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::CameraShake | EffectKind::Emboss | EffectKind::Scanlines => {
                                        let mut amount = effect_amount(effect, "amount", 0.5);
                                        if ui
                                            .add(egui::Slider::new(&mut amount, 0.0..=1.0).text("amount"))
                                            .changed()
                                        {
                                            effect.params = json!({"amount": amount});
                                        }
                                    }
                                    EffectKind::Bitcrusher => {
                                        let mut bits = effect_amount(effect, "bits", 6.0);
                                        if ui
                                            .add(egui::Slider::new(&mut bits, 1.0..=16.0).text("bits"))
                                            .changed()
                                        {
                                            effect.params = json!({"bits": bits});
                                        }
                                    }
                                    EffectKind::AudioEcho => {
                                        for (key, label, range, default) in [
                                            ("delay", "delay ms", 20.0f64..=1000.0f64, 180.0f64),
                                            ("decay", "decay", 0.0..=0.95, 0.4),
                                            ("wet", "wet", 0.0..=1.0, 0.5),
                                        ] {
                                            let mut value = effect_amount(effect, key, default);
                                            if ui
                                                .add(egui::Slider::new(&mut value, range).text(label))
                                                .changed()
                                            {
                                                let mut params = effect.params.clone();
                                                params[key] = serde_json::json!(value);
                                                effect.params = params;
                                            }
                                        }
                                    }
                                    EffectKind::Glitch | EffectKind::Vhs | EffectKind::OldFilm => {
                                        let mut amount = effect_amount(effect, "amount", 0.6);
                                        if ui
                                            .add(egui::Slider::new(&mut amount, 0.0..=1.0).text("amount"))
                                            .changed()
                                        {
                                            effect.params = json!({"amount": amount});
                                        }
                                    }
                                    EffectKind::VideoDenoise => {
                                        let mut strength = effect_amount(effect, "strength", 4.0);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut strength, 0.0..=16.0)
                                                    .text("strength"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({"strength": strength});
                                        }
                                    }
                                    EffectKind::Reverb => {
                                        for (key, label) in [("room", "room"), ("wet", "wet mix")] {
                                            let mut value = effect_amount(effect, key, 0.3);
                                            if ui
                                                .add(egui::Slider::new(&mut value, 0.0..=1.0).text(label))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::Chorus | EffectKind::Flanger => {
                                        for (key, range, label) in [
                                            ("depth", 0.0..=10.0, "depth"),
                                            ("speed", 0.1..=10.0, "speed"),
                                        ] {
                                            let default = if key == "depth" { 1.0 } else { 0.6 };
                                            let mut value = effect_amount(effect, key, default);
                                            if ui
                                                .add(egui::Slider::new(&mut value, range).text(label))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::Tremolo | EffectKind::Vibrato => {
                                        for (key, range, label, default) in [
                                            ("frequency", 0.1..=30.0, "frequency Hz", 5.0),
                                            ("depth", 0.0..=1.0, "depth", 0.5),
                                        ] {
                                            let mut value = effect_amount(effect, key, default);
                                            if ui
                                                .add(egui::Slider::new(&mut value, range).text(label))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::Distortion => {
                                        for (key, range, label, default) in [
                                            ("drive", 0.01..=3.0, "drive", 1.5),
                                            ("threshold", 0.01..=1.0, "threshold", 0.65),
                                        ] {
                                            let mut value = effect_amount(effect, key, default);
                                            if ui
                                                .add(egui::Slider::new(&mut value, range).text(label))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::ParametricEq => {
                                        for (key, range, label, default) in [
                                            ("frequency", 20.0..=20000.0, "frequency", 1000.0),
                                            ("gain", -24.0..=24.0, "gain db", 0.0),
                                            ("width", 0.1..=10.0, "q width", 1.0),
                                        ] {
                                            let mut value = effect_amount(effect, key, default);
                                            if ui
                                                .add(egui::Slider::new(&mut value, range).text(label))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::StereoWidth => {
                                        for (key, range, label, default) in [
                                            ("delay", 1.0..=100.0, "delay ms", 20.0),
                                            ("feedback", 0.0..=0.9, "feedback", 0.3),
                                            ("crossfeed", 0.0..=0.8, "crossfeed", 0.3),
                                            ("drymix", 0.0..=1.0, "dry mix", 0.8),
                                        ] {
                                            let mut value = effect_amount(effect, key, default);
                                            if ui
                                                .add(egui::Slider::new(&mut value, range).text(label))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::PitchShift => {
                                        let mut semitones = effect_amount(effect, "semitones", 0.0);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut semitones, -12.0..=12.0)
                                                    .text("semitones"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({"semitones": semitones});
                                        }
                                    }
                                    EffectKind::NoiseGate => {
                                        for (key, range, label) in [
                                            ("threshold", 0.0001..=0.2, "threshold"),
                                            ("attack", 1.0..=200.0, "attack ms"),
                                            ("release", 20.0..=1000.0, "release ms"),
                                        ] {
                                            let default = match key {
                                                "threshold" => 0.02,
                                                "attack" => 12.0,
                                                _ => 120.0,
                                            };
                                            let mut value = effect_amount(effect, key, default);
                                            if ui
                                                .add(egui::Slider::new(&mut value, range).text(label))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::Deesser => {
                                        for (key, range, label, default) in [
                                            ("intensity", 0.0..=1.0, "intensity", 0.45),
                                            ("frequency", 2500.0..=12000.0, "frequency", 6000.0),
                                        ] {
                                            let mut value = effect_amount(effect, key, default);
                                            if ui
                                                .add(egui::Slider::new(&mut value, range).text(label))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::VoiceEnhance => {
                                        let mut amount = effect_amount(effect, "amount", 0.6);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut amount, 0.0..=1.0)
                                                    .text("amount"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({"amount": amount});
                                        }
                                    }
                                    EffectKind::NoiseReduction => {
                                        let mut amount = effect_amount(effect, "amount", 12.0);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut amount, 1.0..=60.0)
                                                    .text("reduction dB"),
                                            )
                                            .changed()
                                        {
                                            effect.params = json!({"amount": amount});
                                        }
                                    }
                                    EffectKind::Echo => {
                                        let mut delay = effect_amount(effect, "delay", 120.0);
                                        let mut decay = effect_amount(effect, "decay", 0.35);
                                        if ui
                                            .add(egui::Slider::new(&mut delay, 1.0..=1000.0).text("delay ms"))
                                            .changed()
                                        {
                                            effect.params["delay"] = json!(delay);
                                        }
                                        if ui
                                            .add(egui::Slider::new(&mut decay, 0.0..=0.95).text("decay"))
                                            .changed()
                                        {
                                            effect.params["decay"] = json!(decay);
                                        }
                                    }
                                    EffectKind::Compressor => {
                                        for (key, label, range) in [
                                            ("threshold", "threshold", 0.01..=1.0),
                                            ("ratio", "ratio", 1.0..=20.0),
                                            ("attack", "attack", 0.01..=500.0),
                                            ("release", "release", 1.0..=2000.0),
                                        ] {
                                            let mut value = effect_amount(effect, key, 1.0);
                                            if ui
                                                .add(egui::Slider::new(&mut value, range).text(label))
                                                .changed()
                                            {
                                                effect.params[key] = json!(value);
                                            }
                                        }
                                    }
                                    EffectKind::Bass | EffectKind::Treble => {
                                        let mut gain = effect_amount(effect, "gain", 0.0);
                                        if ui
                                            .add(egui::Slider::new(&mut gain, -24.0..=24.0).text("gain dB"))
                                            .changed()
                                        {
                                            effect.params["gain"] = json!(gain);
                                        }
                                        let default_frequency = if effect.kind == EffectKind::Bass { 100.0 } else { 3000.0 };
                                        let range = if effect.kind == EffectKind::Bass { 20.0..=500.0 } else { 1000.0..=12000.0 };
                                        let mut frequency = effect_amount(effect, "frequency", default_frequency);
                                        if ui
                                            .add(egui::Slider::new(&mut frequency, range).text("frequency Hz"))
                                            .changed()
                                        {
                                            effect.params["frequency"] = json!(frequency);
                                        }
                                    }
                                    EffectKind::FadeIn | EffectKind::FadeOut => {
                                        let mut duration = effect_amount(effect, "duration", 0.5);
                                        if ui
                                            .add(
                                                egui::Slider::new(
                                                    &mut duration,
                                                    0.01..=clip.duration.max(0.01),
                                                )
                                                .text("duration"),
                                            )
                                            .changed()
                                        {
                                            effect.params["duration"] = json!(duration);
                                        }
                                        let mut curve = effect
                                            .params
                                            .get("curve")
                                            .and_then(|value| value.as_str())
                                            .unwrap_or("tri")
                                            .to_string();
                                        egui::ComboBox::from_label("curve")
                                            .selected_text(&curve)
                                            .show_ui(ui, |ui| {
                                                for option in [
                                                    "tri", "qsin", "esin", "hsin", "log", "ipar",
                                                    "qua", "cub", "squ", "cbr", "par", "exp",
                                                ] {
                                                    ui.selectable_value(&mut curve, option.into(), option);
                                                }
                                            });
                                        if curve
                                            != effect
                                                .params
                                                .get("curve")
                                                .and_then(|value| value.as_str())
                                                .unwrap_or("tri")
                                        {
                                            effect.params["curve"] = json!(curve);
                                        }
                                    }
                                    EffectKind::Custom(_) => {
                                        if let EffectKind::Custom(filter) = &mut effect.kind {
                                            ui.add(
                                                egui::TextEdit::singleline(filter)
                                                    .hint_text("ffmpeg filter")
                                                    .desired_width(210.0),
                                            );
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            if let Some((from, to)) = move_effect {
                                effects.swap(from, to);
                            }
                            if let Some(index) = remove_effect {
                                effects.remove(index);
                            }
                            ui.horizontal_wrapped(|ui| {
                                ui.label("effect search");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.effect_search)
                                        .hint_text("blur, color, audio...")
                                        .desired_width(150.0),
                                );
                                if ui.small_button("clear").clicked() {
                                    self.effect_search.clear();
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                let effect_query = self.effect_search.trim().to_ascii_lowercase();
                                for (label, kind) in [
                                    ("+bright", EffectKind::Brightness),
                                    ("+contrast", EffectKind::Contrast),
                                    ("+sat", EffectKind::Saturation),
                                    ("+gamma", EffectKind::Gamma),
                                    ("+temp", EffectKind::Temperature),
                                    ("+tint", EffectKind::Tint),
                                    ("+blur", EffectKind::Blur),
                                    ("+sharp", EffectKind::Sharpen),
                                    ("+gray", EffectKind::Grayscale),
                                    ("+sepia", EffectKind::Sepia),
                                    ("+invert", EffectKind::Invert),
                                    ("+hue", EffectKind::HueRotate),
                                    ("+vignette", EffectKind::Vignette),
                                    ("+noise", EffectKind::Noise),
                                    ("+pixel", EffectKind::Pixelate),
                                    ("+stabilize", EffectKind::Stabilize),
                                    ("+motion blur", EffectKind::MotionBlur),
                                    ("+optical flow", EffectKind::MotionInterpolate),
                                    ("+lut", EffectKind::Lut),
                                    ("+echo", EffectKind::Echo),
                                    ("+comp", EffectKind::Compressor),
                                    ("+bass", EffectKind::Bass),
                                    ("+treble", EffectKind::Treble),
                                    ("+loudnorm", EffectKind::LoudnessNormalize),
                                    ("+denoise", EffectKind::NoiseReduction),
                                    ("+gate", EffectKind::NoiseGate),
                                    ("+deesser", EffectKind::Deesser),
                                    ("+voice", EffectKind::VoiceEnhance),
                                    ("+pitch", EffectKind::PitchShift),
                                    ("+reverb", EffectKind::Reverb),
                                    ("+chorus", EffectKind::Chorus),
                                    ("+flanger", EffectKind::Flanger),
                                    ("+tremolo", EffectKind::Tremolo),
                                    ("+vibrato", EffectKind::Vibrato),
                                    ("+distort", EffectKind::Distortion),
                                    ("+eq band", EffectKind::ParametricEq),
                                    ("+width", EffectKind::StereoWidth),
                                    ("+channels", EffectKind::ChannelMapping),
                                    ("+video denoise", EffectKind::VideoDenoise),
                                    ("+curves", EffectKind::Curves),
                                    ("+color balance", EffectKind::ColorBalance),
                                    ("+selective", EffectKind::SelectiveColor),
                                    ("+corner pin", EffectKind::CornerPin),
                                    ("+chroma shift", EffectKind::ChromaticAberration),
                                    ("+mirror", EffectKind::Mirror),
                                    ("+lens", EffectKind::LensDistortion),
                                    ("+skin", EffectKind::SkinSmooth),
                                    ("+amplify", EffectKind::Amplify),
                                    ("+shake", EffectKind::CameraShake),
                                    ("+emboss", EffectKind::Emboss),
                                    ("+scanlines", EffectKind::Scanlines),
                                    ("+a echo", EffectKind::AudioEcho),
                                    ("+bitcrush", EffectKind::Bitcrusher),
                                    ("+glitch", EffectKind::Glitch),
                                    ("+vhs", EffectKind::Vhs),
                                    ("+old film", EffectKind::OldFilm),
                                    ("+edges", EffectKind::EdgeDetect),
                                    ("+posterize", EffectKind::Posterize),
                                    ("+chroma", EffectKind::ChromaKey),
                                    ("+levels", EffectKind::Levels),
                                    ("+wheels", EffectKind::LiftGammaGain),
                                    ("+stroke", EffectKind::Stroke),
                                    ("+vibrance", EffectKind::Vibrance),
                                    ("+dehaze", EffectKind::Dehaze),
                                    ("+shadow", EffectKind::DropShadow),
                                    ("+corners", EffectKind::CornerRadius),
                                    ("+vocal cut", EffectKind::VocalRemoval),
                                    ("+vocal isolate", EffectKind::VocalIsolation),
                                    ("+deinterlace", EffectKind::Deinterlace),
                                    ("+deflicker", EffectKind::Deflicker),
                                    ("+fade in", EffectKind::FadeIn),
                                    ("+fade out", EffectKind::FadeOut),
                                    ("+custom", EffectKind::Custom("hflip".into())),
                                ]
                                .into_iter()
                                .filter(|(label, _)| {
                                    effect_query.is_empty()
                                        || label.to_ascii_lowercase().contains(&effect_query)
                                })
                            {
                                if ui.small_button(label).clicked() {
                                    effects.push(make_effect(kind));
                                }
                            }
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label("looks");
                                for builtin in ["cinematic", "vivid", "vintage", "noir", "warm", "cool"] {
                                    if ui.small_button(builtin).on_hover_text("apply as LUT filter").clicked() {
                                        let mut effect = make_effect(EffectKind::Lut);
                                        effect.params = serde_json::json!({"builtin": builtin});
                                        push_effect_once(&mut effects, effect);
                                    }
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label("voice presets");
                                for (label, semitones, bits) in [
                                    ("deep", -5.0f64, 0.0f64),
                                    ("helium", 6.0, 0.0),
                                    ("chipmunk", 8.0, 0.0),
                                    ("robot", -2.0, 4.0),
                                    ("radio", 0.0, 0.0),
                                ] {
                                    if ui.small_button(label).clicked() {
                                        let mut voice_effects = Vec::new();
                                        if semitones.abs() > 0.01 {
                                            let mut pitch = make_effect(EffectKind::PitchShift);
                                            pitch.params = serde_json::json!({"semitones": semitones});
                                            voice_effects.push(pitch);
                                        }
                                        if bits > 0.0 {
                                            let mut crusher = make_effect(EffectKind::Bitcrusher);
                                            crusher.params = serde_json::json!({"bits": bits});
                                            voice_effects.push(crusher);
                                        }
                                        if label == "radio" {
                                            let mut eq_low = make_effect(EffectKind::ParametricEq);
                                            eq_low.params = serde_json::json!({"frequency": 400.0, "gain": 12.0, "width": 0.7});
                                            let mut eq_high = make_effect(EffectKind::ParametricEq);
                                            eq_high.params = serde_json::json!({"frequency": 3200.0, "gain": 8.0, "width": 0.8});
                                            voice_effects.push(eq_low);
                                            voice_effects.push(eq_high);
                                        }
                                        for effect in voice_effects {
                                            push_effect_once(&mut effects, effect);
                                        }
                                    }
                                }
                            });
                            if effects != original_effects {
                                self.execute(Command::SetEffects {
                                    clip_id: selected.clone(),
                                    effects,
                                });
                            }

                            ui.horizontal_wrapped(|ui| {
                                ui.label("effect template");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.effect_template_name)
                                        .desired_width(90.0),
                                );
                                if ui.small_button("save").clicked() {
                                    self.save_effect_template();
                                }
                                if ui.small_button("apply").clicked() {
                                    self.apply_effect_template();
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label("presets");
                                for preset in ["shake", "punch", "spin", "flash", "vintage", "noir", "dream"] {
                                    if ui.small_button(preset).clicked() {
                                        let mut preset_effects = clip.effects.clone();
                                        let mut preset_keyframes = clip.keyframes.clone();
                                        apply_clip_preset(
                                            preset,
                                            clip,
                                            &mut preset_effects,
                                            &mut preset_keyframes,
                                        );
                                        self.execute(Command::Batch {
                                            commands: vec![
                                                Command::SetEffects {
                                                    clip_id: selected.clone(),
                                                    effects: preset_effects,
                                                },
                                                Command::SetKeyframes {
                                                    clip_id: selected.clone(),
                                                    keyframes: preset_keyframes,
                                                },
                                            ],
                                        });
                                        self.status = format!("applied {preset} preset");
                                    }
                                }
                            });
                            ui.separator();
                            ui.horizontal_wrapped(|ui| {
                                ui.label("keyframes");
                                if ui.small_button("copy").clicked() {
                                    self.keyframes_clipboard = clip.keyframes.clone();
                                    self.status = format!("copied {} keyframe tracks", clip.keyframes.len());
                                }
                                if ui.small_button("paste").clicked()
                                    && !self.keyframes_clipboard.is_empty()
                                {
                                    self.execute(Command::SetKeyframes {
                                        clip_id: selected.clone(),
                                        keyframes: self.keyframes_clipboard.clone(),
                                    });
                                }
                            });
                            let mut keyframes = clip.keyframes.clone();
                            let original_keyframes = keyframes.clone();
                            let local_playhead =
                                (self.playhead - clip.timeline_start).clamp(0.0, clip.duration);
                            let mut properties = vec![
                                "opacity".to_string(),
                                "transform.x".to_string(),
                                "transform.y".to_string(),
                                "transform.scale_x".to_string(),
                                "transform.scale_y".to_string(),
                                "transform.rotation_degrees".to_string(),
                                "volume".to_string(),
                                "pan".to_string(),
                                "speed".to_string(),
                                "crop.left".to_string(),
                                "crop.right".to_string(),
                                "crop.top".to_string(),
                                "crop.bottom".to_string(),
                                "mask.x".to_string(),
                                "mask.y".to_string(),
                                "mask.width".to_string(),
                                "mask.height".to_string(),
                                "mask.feather".to_string(),
                                "mask.rotation".to_string(),
                            ];
                            for effect in &clip.effects {
                                let effect_parameters: Vec<(&str, &str)> = match effect.kind {
                                    EffectKind::Brightness => vec![("brightness", "amount")],
                                    EffectKind::Contrast => vec![("contrast", "amount")],
                                    EffectKind::Saturation => vec![("saturation", "amount")],
                                    EffectKind::Gamma => vec![("gamma", "amount")],
                                    EffectKind::HueRotate => vec![("hue_rotate", "degrees")],
                                    EffectKind::Temperature => vec![("temperature", "kelvin")],
                                    EffectKind::VideoDenoise => vec![("video_denoise", "strength")],
                                    EffectKind::Bass => vec![("bass", "gain"), ("bass", "frequency")],
                                    EffectKind::Treble => {
                                        vec![("treble", "gain"), ("treble", "frequency")]
                                    }
                                    EffectKind::Compressor => vec![
                                        ("compressor", "threshold"),
                                        ("compressor", "ratio"),
                                        ("compressor", "attack"),
                                        ("compressor", "release"),
                                    ],
                                    EffectKind::NoiseReduction => vec![("noise_reduction", "amount")],
                                    EffectKind::NoiseGate => vec![
                                        ("noise_gate", "threshold"),
                                        ("noise_gate", "attack"),
                                        ("noise_gate", "release"),
                                    ],
                                    EffectKind::PitchShift => vec![("pitch_shift", "semitones")],
                                    EffectKind::Distortion => vec![
                                        ("distortion", "drive"),
                                        ("distortion", "threshold"),
                                    ],
                                    EffectKind::ParametricEq => vec![
                                        ("parametric_eq", "frequency"),
                                        ("parametric_eq", "gain"),
                                        ("parametric_eq", "width"),
                                    ],
                                    EffectKind::StereoWidth => vec![
                                        ("stereo_width", "feedback"),
                                        ("stereo_width", "crossfeed"),
                                        ("stereo_width", "drymix"),
                                    ],
                                    EffectKind::Blur => vec![("blur", "sigma")],
                                    EffectKind::Vignette => vec![("vignette", "angle")],
                                    EffectKind::Pixelate => vec![("pixelate", "size")],
                                    EffectKind::ChromaticAberration => vec![
                                        ("chromatic_aberration", "horizontal"),
                                        ("chromatic_aberration", "vertical"),
                                    ],
                                    EffectKind::ColorBalance => vec![
                                        ("color_balance", "red"),
                                        ("color_balance", "green"),
                                        ("color_balance", "blue"),
                                    ],
                                    EffectKind::Curves => vec![
                                        ("curves", "shadows"),
                                        ("curves", "midtones"),
                                        ("curves", "highlights"),
                                    ],
                                    EffectKind::LensDistortion => vec![
                                        ("lens_distortion", "k1"),
                                        ("lens_distortion", "k2"),
                                    ],
                                    EffectKind::Amplify => vec![("amplify", "factor")],
                                    _ => Vec::new(),
                                };
                                for (effect_name, parameter) in effect_parameters {
                                    properties.push(format!(
                                        "effect.{effect_name}.{parameter}"
                                    ));
                                }
                            }
                            for effect in &clip.effects {
                                if effect.kind == EffectKind::CornerPin {
                                    for parameter in ["x0", "y0", "x1", "y1", "x2", "y2", "x3", "y3"] {
                                        properties.push(format!("effect.corner_pin.{parameter}"));
                                    }
                                }
                            }
                            ui.horizontal_wrapped(|ui| {
                                for property in properties {
                                    if ui.small_button(format!("key {property}")).clicked() {
                                        upsert_keyframe(
                                            &mut keyframes,
                                            &property,
                                            local_playhead,
                                            clip_property_value(clip, &property),
                                        );
                                    }
                                }
                            });
                            let mut remove_point = None;
                            for (track_index, track) in keyframes.iter_mut().enumerate() {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(&track.property);
                                    if ui.small_button("remove track").clicked() {
                                        track.points.clear();
                                    }
                                });
                                draw_keyframe_curve(ui, track, clip.duration);
                                for (point_index, point) in track.points.iter_mut().enumerate() {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label("t");
                                        ui.add(egui::DragValue::new(&mut point.time).speed(0.01));
                                        ui.label("v");
                                        ui.add(egui::DragValue::new(&mut point.value).speed(0.01));
                                        egui::ComboBox::from_id_salt((
                                            selected.as_str(),
                                            track_index,
                                            point_index,
                                        ))
                                        .selected_text(easing_label(point.easing))
                                        .show_ui(
                                            ui,
                                            |ui| {
                                                for easing in [
                                                    Easing::Linear,
                                                    Easing::EaseIn,
                                                    Easing::EaseOut,
                                                    Easing::EaseInOut,
                                                    Easing::Bezier,
                                                    Easing::Hold,
                                                ] {
                                                    ui.selectable_value(
                                                        &mut point.easing,
                                                        easing,
                                                        easing_label(easing),
                                                    );
                                                }
                                            },
                                        );
                                        if point.easing == Easing::Bezier {
                                            let mut controls = point
                                                .bezier
                                                .unwrap_or([0.42, 0.0, 0.58, 1.0]);
                                            for (index, label) in
                                                ["x1", "y1", "x2", "y2"].iter().enumerate()
                                            {
                                                ui.label(*label);
                                                ui.add(
                                                    egui::DragValue::new(&mut controls[index])
                                                        .speed(0.01),
                                                );
                                            }
                                            controls[0] = controls[0].clamp(0.0, 1.0);
                                            controls[2] = controls[2].clamp(0.0, 1.0);
                                            point.bezier = Some(controls);
                                        }
                                        if ui.small_button("x").clicked() {
                                            remove_point = Some((track_index, point_index));
                                        }
                                    });
                                }
                            }
                            if let Some((track_index, point_index)) = remove_point {
                                if let Some(track) = keyframes.get_mut(track_index) {
                                    track.points.remove(point_index);
                                }
                            }
                            keyframes.retain(|track| !track.points.is_empty());
                            for track in &mut keyframes {
                                track.points.sort_by(|a, b| {
                                    a.time
                                        .partial_cmp(&b.time)
                                        .unwrap_or(std::cmp::Ordering::Equal)
                                });
                            }
                            if keyframes != original_keyframes {
                                self.execute(Command::SetKeyframes {
                                    clip_id: selected.clone(),
                                    keyframes,
                                });
                            }

                            if clip.asset.media_type == AssetType::Text {
                                ui.separator();
                                ui.label("text");
                                let mut text = clip
                                    .text_content
                                    .clone()
                                    .unwrap_or_else(|| clip.asset.path.clone());
                                if ui.add(egui::TextEdit::multiline(&mut text).desired_rows(3)).changed() {
                                    self.execute(Command::SetTextContent {
                                        clip_id: selected.clone(),
                                        text,
                                    });
                                }
                                let mut style = clip.text_style.clone().unwrap_or_default();
                                let original_style = style.clone();
                                ui.add(
                                    egui::Slider::new(&mut style.font_size, 8.0..=240.0)
                                        .text("font size"),
                                );
                                egui::ComboBox::from_label("align")
                                    .selected_text(match style.align {
                                        TextAlign::Left => "left",
                                        TextAlign::Center => "center",
                                        TextAlign::Right => "right",
                                    })
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut style.align, TextAlign::Left, "left");
                                        ui.selectable_value(
                                            &mut style.align,
                                            TextAlign::Center,
                                            "center",
                                        );
                                        ui.selectable_value(
                                            &mut style.align,
                                            TextAlign::Right,
                                            "right",
                                        );
                                    });
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("font");
                                    let mut font = style.font_file.clone().unwrap_or_default();
                                    if ui.text_edit_singleline(&mut font).changed() {
                                        style.font_file = (!font.trim().is_empty()).then_some(font.clone());
                                    }
                                    if ui.small_button("browse").clicked() {
                                        if let Some(path) = rfd::FileDialog::new()
                                            .add_filter("font", &["ttf", "otf"])
                                            .pick_file()
                                        {
                                            style.font_file =
                                                Some(path.to_string_lossy().into_owned());
                                        }
                                    }
                                });
                                ui.add(
                                    egui::Slider::new(&mut style.border_width, 0.0..=20.0)
                                        .text("border"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut style.line_spacing, -20.0..=80.0)
                                        .text("line spacing"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut style.shadow_x, -30.0..=30.0)
                                        .text("shadow x"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut style.shadow_y, -30.0..=30.0)
                                        .text("shadow y"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut style.box_padding, 0.0..=80.0)
                                        .text("background pad"),
                                );
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("color");
                                    color_picker(ui, &mut style.color);
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("border color");
                                    color_picker(ui, &mut style.border_color);
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("shadow color");
                                    color_picker(ui, &mut style.shadow_color);
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("background");
                                    color_picker(ui, &mut style.background_color);
                                });
                                if style != original_style {
                                    self.execute(Command::SetTextStyle {
                                        clip_id: selected.clone(),
                                        style,
                                    });
                                }
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("animation");
                                    let mut apply_text_animation = |kind: &str| {
                                        let mut keyframes = clip.keyframes.clone();
                                        let duration = clip.duration.max(0.1);
                                        match kind {
                                            "fade" => {
                                                upsert_keyframe(&mut keyframes, "opacity", 0.0, 0.0);
                                                upsert_keyframe(
                                                    &mut keyframes,
                                                    "opacity",
                                                    (0.45_f64).min(duration * 0.3),
                                                    1.0,
                                                );
                                                upsert_keyframe(
                                                    &mut keyframes,
                                                    "opacity",
                                                    (duration - 0.45).max(duration * 0.7),
                                                    1.0,
                                                );
                                                upsert_keyframe(
                                                    &mut keyframes,
                                                    "opacity",
                                                    duration,
                                                    0.0,
                                                );
                                            }
                                            "slide" => {
                                                upsert_keyframe(
                                                    &mut keyframes,
                                                    "transform.y",
                                                    0.0,
                                                    90.0,
                                                );
                                                upsert_keyframe(
                                                    &mut keyframes,
                                                    "transform.y",
                                                    (0.55_f64).min(duration * 0.35),
                                                    0.0,
                                                );
                                            }
                                            "pop" => {
                                                upsert_keyframe(
                                                    &mut keyframes,
                                                    "transform.scale_x",
                                                    0.0,
                                                    0.65,
                                                );
                                                upsert_keyframe(
                                                    &mut keyframes,
                                                    "transform.scale_y",
                                                    0.0,
                                                    0.65,
                                                );
                                                upsert_keyframe(
                                                    &mut keyframes,
                                                    "transform.scale_x",
                                                    (0.38_f64).min(duration * 0.3),
                                                    1.0,
                                                );
                                                upsert_keyframe(
                                                    &mut keyframes,
                                                    "transform.scale_y",
                                                    (0.38_f64).min(duration * 0.3),
                                                    1.0,
                                                );
                                            }
                                            _ => {
                                                keyframes.retain(|track| {
                                                    !matches!(
                                                        track.property.as_str(),
                                                        "opacity"
                                                            | "transform.y"
                                                            | "transform.scale_x"
                                                            | "transform.scale_y"
                                                    )
                                                });
                                            }
                                        }
                                        self.execute(Command::SetKeyframes {
                                            clip_id: selected.clone(),
                                            keyframes,
                                        });
                                    };
                                    if ui.small_button("fade").clicked() {
                                        apply_text_animation("fade");
                                    }
                                    if ui.small_button("slide up").clicked() {
                                        apply_text_animation("slide");
                                    }
                                    if ui.small_button("pop").clicked() {
                                        apply_text_animation("pop");
                                    }
                                    if ui.small_button("clear").clicked() {
                                        apply_text_animation("clear");
                                    }
                                });
                            }
                            ui.horizontal_wrapped(|ui| {
                                if ui.button("Split at playhead").clicked() {
                                    self.execute(Command::SplitClip {
                                        clip_id: selected.clone(),
                                        at: self.playhead,
                                        left_id: format!("{selected}-left"),
                                        right_id: format!("{selected}-right"),
                                    });
                                }
                                if ui.small_button("split all").clicked() {
                                    self.split_all_at_playhead();
                                }
                                if ui.button("Compound").clicked() {
                                    self.compound_selected_clip();
                                }
                                if ui.button("Duplicate").clicked() {
                                    self.execute(Command::DuplicateClip {
                                        clip_id: selected.clone(),
                                    });
                                }
                                if ui.button("Delete").clicked() {
                                    self.execute(Command::RemoveClip {
                                        clip_id: selected.clone(),
                                    });
                                    self.selected_clip = None;
                                }
                                if ui.small_button("group").clicked() {
                                    self.group_selected_clips();
                                }
                                if ui.small_button("grid").clicked() {
                                    self.arrange_selected_clips_grid();
                                }
                                if ui.small_button("multicam").clicked() {
                                    self.multicam_group_selected_clips();
                                }
                                if ui.small_button("sync multicam").clicked() {
                                    self.synchronize_multicam_selected();
                                }
                                ui.label("angle");
                                for angle in 1..=4usize {
                                    if ui.small_button(angle.to_string()).clicked() {
                                        self.multicam_cut(angle);
                                    }
                                }
                                if ui.small_button("ungroup").clicked() {
                                    self.ungroup_selected_clips();
                                }
                                if ui.small_button("enable").clicked() {
                                    self.set_selected_clips_enabled(true);
                                }
                                if ui.small_button("disable").clicked() {
                                    self.set_selected_clips_enabled(false);
                                }
                                if ui.button("Ripple delete").clicked() {
                                    self.execute(Command::RippleDeleteClip {
                                        clip_id: selected.clone(),
                                    });
                                    self.selected_clip = None;
                                }
                                if ui.button("Ripple all").clicked() {
                                    self.execute(Command::Batch {
                                        commands: vec![
                                            Command::RemoveClip {
                                                clip_id: selected.clone(),
                                            },
                                            Command::RippleShiftAfter {
                                                at: clip.end(),
                                                delta: -clip.duration,
                                            },
                                        ],
                                    });
                                    self.selected_clip = None;
                                }
                            });
                        } else {
                            ui.label("selected clip no longer exists");
                        }
                    } else {
                        ui.label("select a timeline clip");
                    }
                } else {
                    ui.label("no project loaded");
                }
                ui.separator();
                ui.label(&self.status);
            });

        egui::TopBottomPanel::bottom("timeline")
            .default_height(250.0)
            .show(ctx, |ui| {
                ui.heading("Timeline");
                let project = self.project().cloned();
                if let Some(project) = project {
                    egui::CollapsingHeader::new("mixer")
                        .default_open(false)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                if ui.small_button("measure LUFS").clicked() {
                                    self.measure_project_loudness();
                                }
                                if let Some(lufs) = self.project_loudness {
                                    ui.label(format!("mix {lufs:.1} LUFS"));
                                }
                                ui.separator();
                                for track in &project.tracks {
                                    if matches!(track.kind, TrackKind::Audio | TrackKind::Video) {
                                        ui.vertical(|ui| {
                                            let mut solo = track.solo;
                                            if ui.checkbox(&mut solo, track.name.clone()).changed()
                                            {
                                                self.execute(Command::SetTrackSolo {
                                                    track_id: track.id.clone(),
                                                    solo,
                                                });
                                            }
                                            let mut volume = track.volume;
                                            if ui
                                                .add(
                                                    egui::Slider::new(&mut volume, 0.0..=2.0)
                                                        .text("volume"),
                                                )
                                                .changed()
                                            {
                                                self.execute(Command::SetTrackVolume {
                                                    track_id: track.id.clone(),
                                                    volume,
                                                });
                                            }
                                            let level = track_playback_level(
                                                &project,
                                                track,
                                                self.playhead,
                                                &self.waveforms,
                                            );
                                            draw_audio_level_meter(ui, level);
                                            let mut ducking = track.ducking;
                                            if ui
                                                .add(
                                                    egui::Slider::new(&mut ducking, 0.0..=1.0)
                                                        .text("ducking"),
                                                )
                                                .changed()
                                            {
                                                self.execute(Command::SetTrackDucking {
                                                    track_id: track.id.clone(),
                                                    amount: ducking,
                                                });
                                            }
                                            let mut automation = track.volume_keyframes.clone();
                                            let original_automation = automation.clone();
                                            ui.horizontal(|ui| {
                                                if ui.small_button("key").clicked() {
                                                    upsert_keyframe(
                                                        &mut automation,
                                                        "track.volume",
                                                        self.playhead,
                                                        volume,
                                                    );
                                                }
                                                if ui.small_button("clear").clicked() {
                                                    automation.clear();
                                                }
                                            });
                                            ui.push_id(&track.id, |ui| {
                                                for track_keyframes in automation.iter_mut() {
                                                    draw_keyframe_curve(
                                                        ui,
                                                        track_keyframes,
                                                        project.duration().max(0.01),
                                                    );
                                                    track_keyframes.points.sort_by(
                                                        |left, right| {
                                                            left.time.total_cmp(&right.time)
                                                        },
                                                    );
                                                }
                                            });
                                            automation
                                                .retain(|keyframes| !keyframes.points.is_empty());
                                            if automation != original_automation {
                                                self.execute(Command::SetTrackVolumeKeyframes {
                                                    track_id: track.id.clone(),
                                                    keyframes: automation,
                                                });
                                            }
                                        });
                                    }
                                }
                            });
                        });
                    ui.horizontal(|ui| {
                        ui.label(format!(
                            "playhead {}",
                            format_timecode(self.playhead, project.frame_rate)
                        ));
                        if ui
                            .button(if self.playing {
                                if self.playback_rate == 1.0 {
                                    "Pause".to_string()
                                } else {
                                    format!("Pause {:.1}x", self.playback_rate)
                                }
                            } else {
                                "Play".to_string()
                            })
                            .clicked()
                        {
                            self.request_playback();
                        }
                        ui.add(
                            egui::Slider::new(&mut self.timeline_zoom, 1.0..=24.0)
                                .text("zoom")
                                .logarithmic(true),
                        );
                        ui.checkbox(&mut self.snapping_enabled, "snap");
                        ui.checkbox(&mut self.loop_playback, "loop");
                        ui.checkbox(&mut self.loop_range_enabled, "range");
                        if self.loop_range_enabled {
                            ui.add(
                                egui::DragValue::new(&mut self.loop_start)
                                    .speed(0.1)
                                    .prefix("in "),
                            );
                            ui.add(
                                egui::DragValue::new(&mut self.loop_end)
                                    .speed(0.1)
                                    .prefix("out "),
                            );
                        }
                        ui.checkbox(&mut self.paste_insert_mode, "ripple paste");
                        if ui.small_button("fit").clicked() {
                            self.timeline_zoom = 1.0;
                            self.timeline_view_start = 0.0;
                        }
                        if ui.button("Split selected").clicked() {
                            self.split_selected_at_playhead();
                        }
                    });
                    if !project.markers.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("markers");
                            let mut remove_marker = None;
                            for marker in &project.markers {
                                if ui
                                    .small_button(format!("{} {:.2}", marker.name, marker.time))
                                    .clicked()
                                {
                                    self.playhead = marker.time;
                                }
                                if ui.small_button(format!("x{}", marker.name)).clicked() {
                                    remove_marker = Some(marker.id.clone());
                                }
                            }
                            if let Some(marker_id) = remove_marker {
                                self.execute(Command::RemoveMarker { marker_id });
                            }
                        });
                    }
                    for clip in project.tracks.iter().flat_map(|track| track.clips.iter()) {
                        if !matches!(clip.asset.media_type, AssetType::Audio | AssetType::Video)
                            || clip.asset.path.is_empty()
                            || self.waveforms.contains_key(&clip.asset.path)
                            || self.waveform_tasks.contains_key(&clip.asset.path)
                            || self.waveform_failures.contains(&clip.asset.path)
                        {
                            continue;
                        }
                        let path = clip.asset.path.clone();
                        let task_path = path.clone();
                        let (sender, receiver) = mpsc::channel();
                        std::thread::spawn(move || {
                            let result = extract_waveform_cached(&task_path, 256)
                                .map_err(|error| error.to_string());
                            let _ = sender.send(result);
                        });
                        self.waveform_tasks.insert(path, receiver);
                    }
                    for clip in project.tracks.iter().flat_map(|track| track.clips.iter()) {
                        if !matches!(clip.asset.media_type, AssetType::Video | AssetType::Image)
                            || clip.asset.path.is_empty()
                        {
                            continue;
                        }
                        for thumbnail_index in 0..THUMBNAILS_PER_CLIP {
                            let key = thumbnail_key(clip, thumbnail_index);
                            if self.thumbnail_textures.contains_key(&key)
                                || self.thumbnail_tasks.contains_key(&key)
                            {
                                continue;
                            }
                            let path = clip
                                .asset
                                .proxy_path
                                .clone()
                                .unwrap_or_else(|| clip.asset.path.clone());
                            let time = clip.source_in
                                + clip.source_duration() * (thumbnail_index as f64 + 0.5)
                                    / THUMBNAILS_PER_CLIP as f64;
                            let (sender, receiver) = mpsc::channel();
                            std::thread::spawn(move || {
                                let result = extract_thumbnail_cached(&path, time)
                                    .map_err(|error| error.to_string());
                                let _ = sender.send(result);
                            });
                            self.thumbnail_tasks.insert(key, receiver);
                        }
                    }
                    if !self.waveform_tasks.is_empty() {
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(150));
                    }
                    let playhead_before_timeline = self.playhead;
                    let mut commands = Vec::new();
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        commands = draw_timeline(
                            ui,
                            &project,
                            &mut self.playhead,
                            &mut self.selected_clip,
                            &mut self.selected_clips,
                            &self.waveforms,
                            &self.thumbnail_textures,
                            &mut self.timeline_zoom,
                            &mut self.timeline_view_start,
                            self.snapping_enabled,
                            self.export_range_enabled
                                .then_some((self.export_range_start, self.export_range_end)),
                        );
                    });
                    for command in commands {
                        self.execute(command);
                    }
                    if self.playing {
                        let duration = project.duration().max(1.0);
                        let visible_duration = (duration / self.timeline_zoom.max(1.0)).max(0.05);
                        if self.playhead < self.timeline_view_start
                            || self.playhead > self.timeline_view_start + visible_duration
                        {
                            let max_start = (duration - visible_duration).max(0.0);
                            self.timeline_view_start =
                                (self.playhead - visible_duration * 0.35).clamp(0.0, max_start);
                        }
                    }
                    if self.playing && (self.playhead - playhead_before_timeline).abs() > 0.12 {
                        self.restart_audio_at_playhead();
                    }
                } else {
                    ui.label("no timeline loaded");
                }
            });

        if self.show_settings {
            egui::Window::new("Project settings")
                .collapsible(true)
                .show(ctx, |ui| {
                    if let Some(project) = self.project().cloned() {
                        let mut width = project.canvas.width;
                        let mut height = project.canvas.height;
                        let mut frame_rate = project.frame_rate;
                        let mut master_volume = project.master_volume;
                        let mut background = project.canvas.background.clone();
                        ui.horizontal(|ui| {
                            ui.label("resolution");
                            ui.add(egui::DragValue::new(&mut width).range(16..=8192));
                            ui.label("x");
                            ui.add(egui::DragValue::new(&mut height).range(16..=8192));
                        });
                        ui.horizontal_wrapped(|ui| {
                            for (label, preset_width, preset_height) in [
                                ("16:9 HD", 1280, 720),
                                ("4K", 3840, 2160),
                                ("9:16", 720, 1280),
                                ("1:1", 1080, 1080),
                            ] {
                                if ui.small_button(label).clicked() {
                                    width = preset_width;
                                    height = preset_height;
                                }
                            }
                        });
                        ui.add(egui::Slider::new(&mut frame_rate, 12.0..=120.0).text("frame rate"));
                        if ui
                            .add(
                                egui::Slider::new(&mut master_volume, 0.0..=2.0)
                                    .text("master volume"),
                            )
                            .changed()
                        {
                            self.execute(Command::SetMasterVolume {
                                volume: master_volume,
                            });
                        }
                        let mut master_keyframes = project.master_keyframes.clone();
                        let original_master_keyframes = master_keyframes.clone();
                        ui.horizontal(|ui| {
                            ui.label("master automation");
                            if ui.small_button("key volume").clicked() {
                                upsert_keyframe(
                                    &mut master_keyframes,
                                    "master.volume",
                                    self.playhead,
                                    master_volume,
                                );
                            }
                        });
                        let mut remove_master_point = None;
                        for (track_index, track) in master_keyframes.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(&track.property);
                                if ui.small_button("clear").clicked() {
                                    track.points.clear();
                                }
                            });
                            draw_keyframe_curve(ui, track, project.duration().max(0.01));
                            for (point_index, point) in track.points.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.label("t");
                                    ui.add(egui::DragValue::new(&mut point.time).speed(0.01));
                                    ui.label("v");
                                    ui.add(
                                        egui::DragValue::new(&mut point.value)
                                            .range(0.0..=4.0)
                                            .speed(0.01),
                                    );
                                    if ui.small_button("x").clicked() {
                                        remove_master_point = Some((track_index, point_index));
                                    }
                                });
                            }
                            track.points.retain(|point| point.time.is_finite());
                            track
                                .points
                                .sort_by(|left, right| left.time.total_cmp(&right.time));
                        }
                        if let Some((track_index, point_index)) = remove_master_point {
                            if let Some(track) = master_keyframes.get_mut(track_index) {
                                if point_index < track.points.len() {
                                    track.points.remove(point_index);
                                }
                            }
                        }
                        master_keyframes.retain(|track| !track.points.is_empty());
                        if master_keyframes != original_master_keyframes {
                            self.execute(Command::SetMasterKeyframes {
                                keyframes: master_keyframes,
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.label("background");
                            color_picker(ui, &mut background);
                        });
                        if ui.button("apply").clicked() {
                            let mut commands = Vec::new();
                            if width != project.canvas.width
                                || height != project.canvas.height
                                || background != project.canvas.background
                            {
                                commands.push(Command::SetCanvas {
                                    width,
                                    height,
                                    background,
                                });
                            }
                            if (frame_rate - project.frame_rate).abs() > 0.000_001 {
                                commands.push(Command::SetFrameRate { frame_rate });
                            }
                            if !commands.is_empty() {
                                self.execute(Command::Batch { commands });
                            }
                        }
                    }
                });
        }

        if self.show_help {
            egui::Window::new("Keyboard shortcuts")
                .collapsible(true)
                .show(ctx, |ui| {
                    ui.label("Space — play/pause; J/K/L — reverse/pause/forward shuttle");
                    ui.label("Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y — undo/redo");
                    ui.label("Ctrl+C / Ctrl+V — copy/paste selected clips");
                    ui.label("Ctrl+B — split selected; Ctrl+Shift+B — split all");
                    ui.label("Delete/Backspace — delete selection");
                    ui.label("Left/Right — frame step; Shift for ten frames; [ / ] — markers; I/O — loop range");
                    ui.label("Ctrl+S — save; Ctrl+E — export");
                    ui.label("Ctrl+A — select all clips; Esc — deselect; Alt+arrows — nudge clip");
                    ui.label("Ctrl+click clips — multi-select; drag selected clip — group move; drag preview — move layer; Ctrl+drag — move mask; wheel — scale; Shift+wheel — rotate");
                    ui.label("? — toggle this help");
                });
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Preview");
                egui::ComboBox::from_label("quality")
                    .selected_text(match self.preview_scale {
                        value if value <= 0.3 => "quarter",
                        value if value <= 0.6 => "half",
                        _ => "full",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.preview_scale, 0.25, "quarter");
                        ui.selectable_value(&mut self.preview_scale, 0.5, "half");
                        ui.selectable_value(&mut self.preview_scale, 1.0, "full");
                    });
                ui.checkbox(&mut self.gpu_preview_enabled, "gpu");
                ui.checkbox(&mut self.adaptive_preview, "adaptive");
                ui.checkbox(&mut self.show_safe_guides, "safe guides");
                ui.checkbox(&mut self.motion_pick_enabled, "pick track point");
            });
            let project = self.project().cloned();
            if let Some(project) = project {
                if self.playing
                    && self.playback_rate > 0.0
                    && self.preview_stream.is_none()
                {
                    let stream_config = ExportConfig {
                        preview_scale: self.effective_preview_scale(),
                        ..ExportConfig::default()
                    };
                    match start_primary_preview_stream(&project, self.playhead, &stream_config)
                    {
                        Ok(stream) => {
                            self.preview_stream_revision = Some(project_revision(&project));
                            self.preview_stream = stream;
                            self.preview_stream_buffer.clear();
                        }
                        Err(error) => {
                            self.status = format!("persistent preview unavailable: {error}");
                        }
                    }
                }
                let refresh_threshold = if self.playing { 0.18 } else { 0.04 };
                let needs_preview_refresh = ((self.preview_time - self.playhead).abs()
                    > refresh_threshold
                    || self.preview_texture.is_none())
                    && self.preview_task.is_none()
                    && self.preview_stream.is_none();
                let mut cache_hit = false;
                if needs_preview_refresh {
                    let cache_key =
                        self.preview_cache_key(&project, self.playhead, self.gpu_preview_enabled);
                    if let Some(image) = self.preview_cache.get(&cache_key).cloned() {
                        self.preview_image = Some(image.clone());
                        self.preview_texture = Some(ctx.load_texture(
                            "rustcut-preview",
                            image,
                            egui::TextureOptions::LINEAR,
                        ));
                        self.preview_time = self.playhead;
                        cache_hit = true;
                    }
                }
                if needs_preview_refresh && !cache_hit {
                    let project = project.clone();
                    let time = self.playhead;
                    let preview_scale = self.effective_preview_scale();
                    let gpu_preview = self.gpu_preview_enabled;
                    let (sender, receiver) = mpsc::channel();
                    std::thread::spawn(move || {
                        let image = if gpu_preview {
                            rustcut::gpu::render_project_gpu_preview(&project, time, preview_scale)
                                .ok()
                                .map(|frame| {
                                    ColorImage::from_rgba_unmultiplied(
                                        [frame.width as usize, frame.height as usize],
                                        &frame.rgba,
                                    )
                                })
                                .or_else(|| load_preview_frame(&project, time, preview_scale))
                        } else {
                            load_preview_frame(&project, time, preview_scale)
                        };
                        let _ = sender.send((time, image));
                    });
                    self.preview_task = Some(receiver);
                }
                if let Some(texture) = &self.preview_texture {
                    let available = ui.available_size();
                    let image_aspect = texture.aspect_ratio();
                    let width = available.x.min(available.y * image_aspect);
                    let size = Vec2::new(width, width / image_aspect);
                    let mut clicked_motion_center = None;
                    let mut dragged_canvas_delta = None;
                    let mut preview_wheel = None;
                    let mut dragged_mask_delta = None;
                    ui.centered_and_justified(|ui| {
                        let response = ui.image((texture.id(), size));
                        if !self.motion_pick_enabled && response.dragged() {
                            let delta = response.drag_delta();
                            if delta.length_sq() > 0.0 {
                                if ui.input(|input| input.modifiers.ctrl) {
                                    dragged_mask_delta = Some((
                                        f64::from(delta.x) / response.rect.width().max(1.0) as f64,
                                        f64::from(delta.y) / response.rect.height().max(1.0) as f64,
                                    ));
                                } else {
                                    dragged_canvas_delta = Some((
                                        f64::from(delta.x) * project.canvas.width as f64
                                            / response.rect.width().max(1.0) as f64,
                                        f64::from(delta.y) * project.canvas.height as f64
                                            / response.rect.height().max(1.0) as f64,
                                    ));
                                }
                            }
                        }
                        if response.hovered() && !self.motion_pick_enabled {
                            let scroll = ui.input(|input| input.smooth_scroll_delta.y);
                            if scroll.abs() > 0.01 {
                                let rotate = ui.input(|input| input.modifiers.shift);
                                preview_wheel = Some((scroll, rotate));
                            }
                        }
                        if self.motion_pick_enabled && response.clicked() {
                            if let Some(pointer) = response.interact_pointer_pos() {
                                clicked_motion_center = Some((
                                    f64::from(
                                        (pointer.x - response.rect.left()) / response.rect.width(),
                                    )
                                    .clamp(0.0, 1.0),
                                    f64::from(
                                        (pointer.y - response.rect.top()) / response.rect.height(),
                                    )
                                    .clamp(0.0, 1.0),
                                ));
                            }
                        }
                        if let Some(selected) = &self.selected_clip
                            && let Some((_, clip)) = project.find_clip(selected)
                            && matches!(
                                clip.asset.media_type,
                                AssetType::Video
                                    | AssetType::Image
                                    | AssetType::Generated
                                    | AssetType::Compound
                            )
                        {
                            let center = Pos2::new(
                                response.rect.center().x
                                    + (clip.transform.x as f32 / project.canvas.width.max(1) as f32)
                                        * response.rect.width(),
                                response.rect.center().y
                                    + (clip.transform.y as f32 / project.canvas.height.max(1) as f32)
                                        * response.rect.height(),
                            );
                            ui.painter().circle_stroke(
                                center,
                                5.0,
                                Stroke::new(1.5_f32, Color32::from_rgb(255, 100, 220)),
                            );
                            ui.painter().line_segment(
                                [Pos2::new(center.x - 10.0, center.y), Pos2::new(center.x + 10.0, center.y)],
                                Stroke::new(1.0_f32, Color32::from_rgb(255, 100, 220)),
                            );
                            ui.painter().line_segment(
                                [Pos2::new(center.x, center.y - 10.0), Pos2::new(center.x, center.y + 10.0)],
                                Stroke::new(1.0_f32, Color32::from_rgb(255, 100, 220)),
                            );
                        }
                        if let Some(selected) = &self.selected_clip
                            && let Some((_, clip)) = project.find_clip(selected)
                            && let Some(mask) = &clip.mask
                        {
                            let mask_rect = Rect::from_min_size(
                                Pos2::new(
                                    response.rect.left()
                                        + mask.x as f32 * response.rect.width(),
                                    response.rect.top()
                                        + mask.y as f32 * response.rect.height(),
                                ),
                                Vec2::new(
                                    mask.width as f32 * response.rect.width(),
                                    mask.height as f32 * response.rect.height(),
                                ),
                            );
                            ui.painter().rect_stroke(
                                mask_rect,
                                0.0,
                                Stroke::new(1.5_f32, Color32::from_rgb(86, 218, 128)),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if let Some((center_x, center_y)) = self.motion_center {
                            let center = Pos2::new(
                                response.rect.left() + center_x as f32 * response.rect.width(),
                                response.rect.top() + center_y as f32 * response.rect.height(),
                            );
                            ui.painter().circle_stroke(
                                center,
                                8.0,
                                Stroke::new(2.0_f32, Color32::LIGHT_GREEN),
                            );
                            ui.painter().line_segment(
                                [
                                    Pos2::new(center.x - 14.0, center.y),
                                    Pos2::new(center.x + 14.0, center.y),
                                ],
                                Stroke::new(1.0_f32, Color32::LIGHT_GREEN),
                            );
                            ui.painter().line_segment(
                                [
                                    Pos2::new(center.x, center.y - 14.0),
                                    Pos2::new(center.x, center.y + 14.0),
                                ],
                                Stroke::new(1.0_f32, Color32::LIGHT_GREEN),
                            );
                        }
                        if self.show_safe_guides {
                            let painter = ui.painter();
                            let rect = response.rect;
                            for (fraction, color) in [
                                (0.9, Color32::from_rgba_unmultiplied(255, 210, 60, 180)),
                                (0.8, Color32::from_rgba_unmultiplied(255, 100, 100, 180)),
                            ] {
                                let width = rect.width() * fraction;
                                let height = rect.height() * fraction;
                                let guide = Rect::from_center_size(rect.center(), Vec2::new(width, height));
                                painter.rect_stroke(
                                    guide,
                                    0.0,
                                    Stroke::new(1.0_f32, color),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            painter.line_segment(
                                [rect.center_top(), rect.center_bottom()],
                                Stroke::new(0.7_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 80)),
                            );
                            painter.line_segment(
                                [rect.left_center(), rect.right_center()],
                                Stroke::new(0.7_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 80)),
                            );
                        }
                    });
                    if let Some((scroll, rotate)) = preview_wheel {
                        if let Some(selected) = self.selected_clip.clone()
                            && let Some((_, clip)) = project.find_clip(&selected)
                            && matches!(
                                clip.asset.media_type,
                                AssetType::Video
                                    | AssetType::Image
                                    | AssetType::Generated
                                    | AssetType::Compound
                            )
                        {
                            let mut transform = clip.transform.clone();
                            if rotate {
                                transform.rotation_degrees += f64::from(scroll) * 0.15;
                            } else {
                                let factor = (1.0 + f64::from(scroll) * 0.002).clamp(0.9, 1.1);
                                transform.scale_x = (transform.scale_x * factor).clamp(0.01, 20.0);
                                transform.scale_y = (transform.scale_y * factor).clamp(0.01, 20.0);
                            }
                            self.execute(Command::SetTransform {
                                clip_id: selected,
                                transform,
                            });
                            self.status = if rotate {
                                "rotated selected layer in preview".into()
                            } else {
                                "scaled selected layer in preview".into()
                            };
                        }
                    }
                    if let Some((dx, dy)) = dragged_mask_delta {
                        if let Some(selected) = self.selected_clip.clone()
                            && let Some((_, clip)) = project.find_clip(&selected)
                            && let Some(mut mask) = clip.mask.clone()
                        {
                            mask.x = (mask.x + dx).clamp(0.0, 1.0);
                            mask.y = (mask.y + dy).clamp(0.0, 1.0);
                            self.execute(Command::SetMask {
                                clip_id: selected,
                                mask: Some(mask),
                            });
                            self.status = "moved selected mask in preview".into();
                        }
                    }
                    if let Some((dx, dy)) = dragged_canvas_delta {
                        if let Some(selected) = self.selected_clip.clone()
                            && let Some((_, clip)) = project.find_clip(&selected)
                            && matches!(
                                clip.asset.media_type,
                                AssetType::Video
                                    | AssetType::Image
                                    | AssetType::Generated
                                    | AssetType::Compound
                            )
                        {
                            let mut transform = clip.transform.clone();
                            transform.x += dx;
                            transform.y += dy;
                            self.execute(Command::SetTransform {
                                clip_id: selected,
                                transform,
                            });
                            self.status = "moved selected layer in preview".into();
                        }
                    }
                    if let Some(center) = clicked_motion_center {
                        self.motion_center = Some(center);
                        self.motion_pick_enabled = false;
                        self.status = format!(
                            "motion tracking point {:.0}% / {:.0}%",
                            center.0 * 100.0,
                            center.1 * 100.0
                        );
                    }
                } else {
                    ui.label("no decodable source frame at playhead");
                }
                if let Some(image) = &self.preview_image {
                    egui::CollapsingHeader::new("scopes")
                        .default_open(false)
                        .show(ui, |ui| {
                            draw_rgb_histogram(ui, image);
                            ui.horizontal(|ui| {
                                draw_waveform_scope(ui, image);
                                draw_vectorscope(ui, image);
                            });
                        });
                }
                ui.label("preview is composited asynchronously; export additionally renders timing, fades, speed, and audio");
            } else {
                ui.label("open a project to preview");
            }
        });
        self.last_playhead = self.playhead;
    }
}

fn draw_rgb_histogram(ui: &mut egui::Ui, image: &ColorImage) {
    const BINS: usize = 64;
    let mut red = [0u32; BINS];
    let mut green = [0u32; BINS];
    let mut blue = [0u32; BINS];
    let mut luma = [0u32; BINS];
    for pixel in &image.pixels {
        red[(usize::from(pixel.r()) * BINS / 256).min(BINS - 1)] += 1;
        green[(usize::from(pixel.g()) * BINS / 256).min(BINS - 1)] += 1;
        blue[(usize::from(pixel.b()) * BINS / 256).min(BINS - 1)] += 1;
        let luminance = (0.2126 * f32::from(pixel.r())
            + 0.7152 * f32::from(pixel.g())
            + 0.0722 * f32::from(pixel.b())) as usize;
        luma[(luminance * BINS / 256).min(BINS - 1)] += 1;
    }
    let maximum = red
        .iter()
        .chain(green.iter())
        .chain(blue.iter())
        .chain(luma.iter())
        .copied()
        .max()
        .unwrap_or(1)
        .max(1) as f32;
    let desired = Vec2::new(ui.available_width().max(180.0), 82.0);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 10.0, Color32::from_rgb(3, 4, 4));
    let draw_series = |values: &[u32; BINS], color: Color32| {
        let points = values
            .iter()
            .enumerate()
            .map(|(index, value)| {
                Pos2::new(
                    rect.left() + rect.width() * index as f32 / (BINS - 1) as f32,
                    rect.bottom() - (rect.height() - 5.0) * (*value as f32 / maximum).sqrt() - 2.0,
                )
            })
            .collect::<Vec<_>>();
        painter.add(egui::Shape::line(points, Stroke::new(1.2_f32, color)));
    };
    draw_series(&red, Color32::from_rgb(230, 60, 60));
    draw_series(&green, Color32::from_rgb(70, 220, 90));
    draw_series(&blue, Color32::from_rgb(70, 130, 240));
    draw_series(&luma, Color32::from_rgba_unmultiplied(240, 240, 240, 180));
}

fn draw_waveform_scope(ui: &mut egui::Ui, image: &ColorImage) {
    let columns = image.width().max(1);
    let rows = 64usize;
    let mut luma_columns = vec![vec![0u32; rows]; columns];
    for y in 0..image.height() {
        for x in 0..columns {
            let pixel = image[(x, y)];
            let luminance = (0.2126 * f32::from(pixel.r())
                + 0.7152 * f32::from(pixel.g())
                + 0.0722 * f32::from(pixel.b()))
            .clamp(0.0, 255.0);
            let row = (luminance as usize * rows / 256).min(rows - 1);
            luma_columns[x][row] += 1;
        }
    }
    let maximum = luma_columns
        .iter()
        .flat_map(|column| column.iter())
        .copied()
        .max()
        .unwrap_or(1)
        .max(1) as f32;
    let desired = Vec2::new((ui.available_width() * 0.62).max(140.0), 82.0);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 10.0, Color32::from_rgb(3, 4, 4));
    for row in 1..4 {
        let y = rect.top() + rect.height() * row as f32 / 4.0;
        painter.line_segment(
            [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
            Stroke::new(0.5_f32, Color32::from_rgb(18, 20, 21)),
        );
    }
    for (x, column) in luma_columns.iter().enumerate() {
        let screen_x = rect.left() + rect.width() * x as f32 / columns.max(1) as f32;
        for (row, count) in column.iter().enumerate() {
            if *count == 0 {
                continue;
            }
            let intensity = (*count as f32 / maximum).sqrt();
            let screen_y = rect.bottom() - rect.height() * (row + 1) as f32 / rows as f32;
            painter.rect_filled(
                Rect::from_min_size(
                    Pos2::new(screen_x, screen_y),
                    Vec2::new((rect.width() / columns as f32).max(1.0), 1.4),
                ),
                0.0,
                Color32::from_rgba_unmultiplied(110, 230, 150, (70.0 + intensity * 185.0) as u8),
            );
        }
    }
}

fn draw_vectorscope(ui: &mut egui::Ui, image: &ColorImage) {
    let size = 82.0;
    let desired = Vec2::new(size, size);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let center = rect.center();
    let radius = size * 0.46;
    painter.rect_filled(rect, 10.0, Color32::from_rgb(3, 4, 4));
    painter.circle_stroke(
        center,
        radius,
        Stroke::new(1.0_f32, Color32::from_rgb(24, 26, 28)),
    );
    painter.circle_stroke(
        center,
        radius * 0.5,
        Stroke::new(0.6_f32, Color32::from_rgb(14, 16, 17)),
    );
    painter.line_segment(
        [
            Pos2::new(center.x - radius, center.y),
            Pos2::new(center.x + radius, center.y),
        ],
        Stroke::new(0.5_f32, Color32::from_rgb(14, 16, 17)),
    );
    painter.line_segment(
        [
            Pos2::new(center.x, center.y - radius),
            Pos2::new(center.x, center.y + radius),
        ],
        Stroke::new(0.5_f32, Color32::from_rgb(14, 16, 17)),
    );
    let step = (image.width().max(1) / 160).max(1);
    for y in (0..image.height()).step_by(step) {
        for x in (0..image.width()).step_by(step) {
            let pixel = image[(x, y)];
            let red = f32::from(pixel.r()) / 255.0;
            let green = f32::from(pixel.g()) / 255.0;
            let blue = f32::from(pixel.b()) / 255.0;
            let cb = -0.1687 * red - 0.3313 * green + 0.5 * blue;
            let cr = 0.5 * red - 0.4187 * green - 0.0813 * blue;
            let position = Pos2::new(center.x + cr * radius * 1.8, center.y - cb * radius * 1.8);
            if rect.contains(position) {
                painter.circle_filled(
                    position,
                    0.8,
                    Color32::from_rgba_unmultiplied(255, 120, 190, 115),
                );
            }
        }
    }
}

fn track_playback_level(
    project: &Project,
    track: &Track,
    playhead: f64,
    waveforms: &HashMap<String, Vec<f64>>,
) -> f64 {
    if track.muted || (project.tracks.iter().any(|item| item.solo) && !track.solo) {
        return 0.0;
    }
    let mut level = 0.0f64;
    for clip in &track.clips {
        if !clip.enabled || !(clip.timeline_start <= playhead && playhead < clip.end()) {
            continue;
        }
        let Some(peaks) = waveforms.get(&clip.asset.path) else {
            continue;
        };
        if peaks.is_empty() {
            continue;
        }
        let local =
            ((playhead - clip.timeline_start) / clip.duration.max(0.000_001)).clamp(0.0, 0.999_999);
        let index = (local * peaks.len() as f64) as usize;
        let maximum = peaks.iter().copied().fold(0.000_001, f64::max);
        level =
            level.max((peaks[index] / maximum).clamp(0.0, 1.0) * clip.volume.abs().min(2.0) / 2.0);
    }
    (level * track.volume.abs().min(2.0)).clamp(0.0, 1.0)
}

fn draw_audio_level_meter(ui: &mut egui::Ui, level: f64) {
    let desired = Vec2::new(ui.available_width().max(90.0), 8.0);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 8.0, Color32::from_rgb(7, 8, 9));
    let fill_width = rect.width() * level.clamp(0.0, 1.0) as f32;
    if fill_width > 0.5 {
        let color = if level > 0.85 {
            Color32::from_rgb(235, 70, 60)
        } else if level > 0.6 {
            Color32::from_rgb(240, 190, 60)
        } else {
            Color32::from_rgb(75, 220, 110)
        };
        painter.rect_filled(
            Rect::from_min_size(rect.min, Vec2::new(fill_width, rect.height())),
            2.0,
            color,
        );
    }
}

fn synthesize_text_to_speech(text: &str) -> Result<String, String> {
    let cache_dir = cache_directory("speech");
    let _ = std::fs::create_dir_all(&cache_dir);
    let digest = text.bytes().fold(0xcbf29ce484222325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    let output = cache_dir.join(format!("speech-{digest:016x}.wav"));
    if output.exists() {
        return Ok(output.to_string_lossy().into_owned());
    }
    if let Ok(piper) = std::env::var("RUSTCUT_PIPER_BIN") {
        let model = std::env::var("RUSTCUT_PIPER_MODEL")
            .map_err(|_| "RUSTCUT_PIPER_MODEL must point to a Piper voice model".to_string())?;
        let mut child = ProcessCommand::new(piper)
            .arg("-m")
            .arg(model)
            .arg("-f")
            .arg(&output)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("piper execution failed: {error}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            let _ = stdin.write_all(text.as_bytes());
        }
        let result = child
            .wait_with_output()
            .map_err(|error| format!("piper execution failed: {error}"))?;
        if result.status.success() && output.exists() {
            return Ok(output.to_string_lossy().into_owned());
        }
        return Err(String::from_utf8_lossy(&result.stderr).trim().to_owned());
    }
    let executable = ["espeak-ng", "espeak"].into_iter().find(|candidate| {
        ProcessCommand::new("which")
            .arg(candidate)
            .output()
            .is_ok_and(|output| output.status.success())
    });
    let Some(executable) = executable else {
        return Err(
            "no local speech engine found; install espeak-ng or configure RUSTCUT_PIPER_BIN/RUSTCUT_PIPER_MODEL"
                .into(),
        );
    };
    let mut command = ProcessCommand::new(executable);
    command.arg("-w").arg(&output);
    if let Ok(voice) = std::env::var("RUSTCUT_TTS_VOICE") {
        if !voice.trim().is_empty() {
            command.arg("-v").arg(voice);
        }
    }
    command.arg(text);
    let result = command
        .output()
        .map_err(|error| format!("speech engine execution failed: {error}"))?;
    if result.status.success() && output.exists() {
        Ok(output.to_string_lossy().into_owned())
    } else {
        Err(String::from_utf8_lossy(&result.stderr).trim().to_owned())
    }
}

fn transcribe_project_captions(project: &Project) -> Result<Vec<Caption>, String> {
    let cache_dir = cache_directory("captions");
    let audio = render_audio_mix(project, &cache_dir).map_err(|error| error.to_string())?;
    let executable = std::env::var("RUSTCUT_WHISPER_BIN")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            ["whisper-cli", "whisper.cpp", "whisper"]
                .into_iter()
                .find(|candidate| {
                    ProcessCommand::new("which")
                        .arg(candidate)
                        .output()
                        .is_ok_and(|output| output.status.success())
                })
                .map(str::to_owned)
        })
        .ok_or_else(|| {
            "whisper.cpp executable not found; install whisper-cli or set RUSTCUT_WHISPER_BIN"
                .to_string()
        })?;
    let model = std::env::var("RUSTCUT_WHISPER_MODEL")
        .ok()
        .filter(|value| Path::new(value).exists())
        .or_else(|| {
            let home = std::env::var_os("HOME").map(PathBuf::from)?;
            [
                home.join(".cache/whisper/ggml-base.en.bin"),
                home.join(".cache/whisper/ggml-base.bin"),
                home.join("models/ggml-base.en.bin"),
                home.join("models/ggml-base.bin"),
            ]
            .into_iter()
            .find(|path| path.exists())
            .map(|path| path.to_string_lossy().into_owned())
        })
        .ok_or_else(|| {
            "whisper model not found; set RUSTCUT_WHISPER_MODEL to a ggml model".to_string()
        })?;
    let output_base = cache_dir.join(format!("transcript-{}", std::process::id()));
    let srt_path = output_base.with_extension("srt");
    let _ = std::fs::remove_file(&srt_path);
    let mut command = ProcessCommand::new(executable);
    command
        .arg("-m")
        .arg(model)
        .arg("-f")
        .arg(audio)
        .arg("-osrt")
        .arg("-of")
        .arg(&output_base);
    if let Ok(language) = std::env::var("RUSTCUT_WHISPER_LANGUAGE") {
        if !language.trim().is_empty() {
            command.arg("-l").arg(language);
        }
    }
    let output = command
        .output()
        .map_err(|error| format!("whisper execution failed: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let contents = std::fs::read_to_string(&srt_path)
        .map_err(|error| format!("whisper did not write captions: {error}"))?;
    let captions = parse_srt(&contents);
    if captions.is_empty() {
        Err("whisper produced no captions".into())
    } else {
        Ok(captions)
    }
}

fn quantize_to_frame(time: f64, frame_rate: f64) -> f64 {
    (time * frame_rate.max(1.0)).round() / frame_rate.max(1.0)
}

fn replace_extension(path: &str, extension: &str) -> String {
    let mut path = PathBuf::from(path);
    path.set_extension(extension);
    path.to_string_lossy().into_owned()
}

fn format_timecode(seconds: f64, frame_rate: f64) -> String {
    let fps = frame_rate.max(1.0);
    let total_frames = (seconds.max(0.0) * fps).round() as u64;
    let frames = total_frames % fps.round().max(1.0) as u64;
    let total_seconds = total_frames / fps.round().max(1.0) as u64;
    let hours = total_seconds / 3600;
    let minutes = (total_seconds / 60) % 60;
    let secs = total_seconds % 60;
    format!("{hours:02}:{minutes:02}:{secs:02}:{frames:02}")
}

fn clip_property_value(clip: &Clip, property: &str) -> f64 {
    match property {
        "opacity" => clip.opacity,
        "transform.x" => clip.transform.x,
        "transform.y" => clip.transform.y,
        "transform.scale_x" => clip.transform.scale_x,
        "transform.scale_y" => clip.transform.scale_y,
        "transform.rotation_degrees" => clip.transform.rotation_degrees,
        "speed" => clip.speed,
        "volume" => clip.volume,
        "pan" => clip.pan,
        "crop.left" => clip.crop.left,
        "crop.right" => clip.crop.right,
        "crop.top" => clip.crop.top,
        "crop.bottom" => clip.crop.bottom,
        "mask.x" => clip.mask.as_ref().map(|mask| mask.x).unwrap_or(0.0),
        "mask.y" => clip.mask.as_ref().map(|mask| mask.y).unwrap_or(0.0),
        "mask.width" => clip.mask.as_ref().map(|mask| mask.width).unwrap_or(1.0),
        "mask.height" => clip.mask.as_ref().map(|mask| mask.height).unwrap_or(1.0),
        "mask.feather" => clip.mask.as_ref().map(|mask| mask.feather).unwrap_or(0.0),
        "mask.rotation" => clip
            .mask
            .as_ref()
            .map(|mask| mask.rotation_degrees)
            .unwrap_or(0.0),
        _ => {
            if let Some(property) = property.strip_prefix("effect.") {
                let mut parts = property.split('.');
                let effect_name = parts.next().unwrap_or("");
                let parameter = parts.next().unwrap_or("amount");
                clip.effects
                    .iter()
                    .find(|effect| {
                        matches!(
                            (&effect.kind, effect_name),
                            (EffectKind::Brightness, "brightness")
                                | (EffectKind::Contrast, "contrast")
                                | (EffectKind::Saturation, "saturation")
                                | (EffectKind::Gamma, "gamma")
                                | (EffectKind::HueRotate, "hue_rotate")
                                | (EffectKind::Temperature, "temperature")
                                | (EffectKind::Blur, "blur")
                                | (EffectKind::Vignette, "vignette")
                                | (EffectKind::Pixelate, "pixelate")
                                | (EffectKind::VideoDenoise, "video_denoise")
                                | (EffectKind::Bass, "bass")
                                | (EffectKind::Treble, "treble")
                                | (EffectKind::Compressor, "compressor")
                                | (EffectKind::NoiseReduction, "noise_reduction")
                                | (EffectKind::NoiseGate, "noise_gate")
                                | (EffectKind::PitchShift, "pitch_shift")
                                | (EffectKind::Distortion, "distortion")
                                | (EffectKind::ParametricEq, "parametric_eq")
                                | (EffectKind::StereoWidth, "stereo_width")
                                | (EffectKind::ChromaticAberration, "chromatic_aberration")
                                | (EffectKind::ColorBalance, "color_balance")
                                | (EffectKind::Curves, "curves")
                                | (EffectKind::LensDistortion, "lens_distortion")
                                | (EffectKind::Amplify, "amplify")
                        )
                    })
                    .and_then(|effect| effect.params.get(parameter))
                    .and_then(|value| value.as_f64())
                    .unwrap_or(match effect_name {
                        "brightness" => 0.0,
                        "hue_rotate" => 90.0,
                        _ => 1.0,
                    })
            } else {
                0.0
            }
        }
    }
}

fn draw_keyframe_curve(ui: &mut egui::Ui, track: &mut KeyframeTrack, duration: f64) -> bool {
    if track.points.len() < 2 {
        return false;
    }
    let desired = Vec2::new(ui.available_width().max(120.0), 52.0);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let response = ui.interact(
        rect,
        ui.id().with(("keyframe-curve", &track.property)),
        egui::Sense::click_and_drag(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 10.0, Color32::from_rgb(5, 6, 7));
    let min_value = track
        .points
        .iter()
        .map(|point| point.value)
        .fold(f64::INFINITY, f64::min);
    let max_value = track
        .points
        .iter()
        .map(|point| point.value)
        .fold(f64::NEG_INFINITY, f64::max);
    let spread = (max_value - min_value).max(0.000_001);
    let time_max = duration.max(
        track
            .points
            .iter()
            .map(|point| point.time)
            .fold(0.0, f64::max),
    );
    let position = |time: f64, value: f64| {
        Pos2::new(
            rect.left() + (time / time_max.max(0.000_001)) as f32 * rect.width(),
            rect.bottom() - ((value - min_value) / spread) as f32 * (rect.height() - 8.0) - 4.0,
        )
    };
    let mut samples = Vec::new();
    for index in 0..=80 {
        let time = time_max * index as f64 / 80.0;
        if let Some(value) = sample_keyframes(&track.points, time) {
            samples.push(position(time, value));
        }
    }
    if samples.len() > 1 {
        painter.add(egui::Shape::line(
            samples,
            Stroke::new(1.5_f32, Color32::from_rgb(86, 218, 128)),
        ));
    }
    let mut changed = false;
    let drag_state_id = ui.id().with(("keyframe-drag", &track.property));
    if response.drag_started() {
        if let Some(pointer) = response.interact_pointer_pos() {
            if let Some((index, _)) = track
                .points
                .iter()
                .enumerate()
                .map(|(index, point)| {
                    let position = position(point.time, point.value);
                    (index, position.distance(pointer))
                })
                .filter(|(_, distance)| *distance <= 12.0)
                .min_by(|left, right| left.1.total_cmp(&right.1))
            {
                ui.ctx()
                    .data_mut(|data| data.insert_temp(drag_state_id, index));
            }
        }
    }
    if response.dragged() {
        if let (Some(index), Some(pointer)) = (
            ui.ctx().data(|data| data.get_temp::<usize>(drag_state_id)),
            response.interact_pointer_pos(),
        ) {
            if let Some(point) = track.points.get_mut(index) {
                let next_time = ((pointer.x - rect.left()) as f64 / rect.width().max(1.0) as f64
                    * time_max)
                    .clamp(0.0, time_max);
                let normalized = ((rect.bottom() - 4.0 - pointer.y) as f64
                    / (rect.height() - 8.0).max(1.0) as f64)
                    .clamp(0.0, 1.0);
                let next_value = min_value + normalized * spread;
                if (point.time - next_time).abs() > 0.000_001
                    || (point.value - next_value).abs() > 0.000_001
                {
                    point.time = next_time;
                    point.value = next_value;
                    changed = true;
                }
            }
        }
    }
    if response.drag_stopped() {
        ui.ctx()
            .data_mut(|data| data.remove::<usize>(drag_state_id));
    }
    for point in &track.points {
        painter.circle_filled(position(point.time, point.value), 3.0, Color32::from_gray(226));
    }
    changed
}

fn upsert_keyframe(keyframes: &mut Vec<KeyframeTrack>, property: &str, time: f64, value: f64) {
    if let Some(track) = keyframes
        .iter_mut()
        .find(|track| track.property == property)
    {
        if let Some(point) = track
            .points
            .iter_mut()
            .find(|point| (point.time - time).abs() < 0.000_001)
        {
            point.value = value;
        } else {
            track.points.push(Keyframe {
                time,
                value,
                easing: Easing::Linear,
                bezier: None,
            });
        }
    } else {
        keyframes.push(KeyframeTrack {
            property: property.into(),
            points: vec![Keyframe {
                time,
                value,
                easing: Easing::Linear,
                bezier: None,
            }],
        });
    }
}

fn color_picker(ui: &mut egui::Ui, value: &mut String) {
    let parse_hex = |text: &str| {
        let hex = text.trim().split('@').next().unwrap_or("").trim_start_matches('#');
        match hex {
            "black" => return Some(Color32::BLACK),
            "white" => return Some(Color32::from_gray(240)),
            "red" => return Some(Color32::from_rgb(220, 60, 60)),
            "green" => return Some(Color32::from_rgb(70, 180, 100)),
            "blue" => return Some(Color32::from_rgb(70, 130, 220)),
            _ => {}
        }
        if hex.len() >= 6 {
            let red = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let green = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let blue = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(Color32::from_rgb(red, green, blue))
        } else {
            None
        }
    };
    let mut color = parse_hex(value).unwrap_or(Color32::BLACK);
    if ui.color_edit_button_srgba(&mut color).changed() {
        *value = format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b());
    }
    ui.add(egui::TextEdit::singleline(value).desired_width(64.0));
}

fn clip_color(color: Option<&str>) -> Color32 {
    match color {
        Some("green") => Color32::from_rgb(18, 62, 35),
        Some("yellow") => Color32::from_rgb(55, 48, 18),
        Some("orange") => Color32::from_rgb(64, 34, 17),
        Some("red") => Color32::from_rgb(62, 22, 22),
        Some("purple") => Color32::from_rgb(42, 27, 58),
        _ => Color32::from_rgb(18, 24, 28),
    }
}

fn transition_kind_label(kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::FadeBlack => "fade black",
        TransitionKind::FadeWhite => "fade white",
        TransitionKind::Dissolve => "dissolve",
        TransitionKind::WipeLeft => "wipe left",
        TransitionKind::WipeRight => "wipe right",
        TransitionKind::WipeUp => "wipe up",
        TransitionKind::WipeDown => "wipe down",
        TransitionKind::SlideLeft => "slide left",
        TransitionKind::SlideRight => "slide right",
        TransitionKind::SlideUp => "slide up",
        TransitionKind::SlideDown => "slide down",
        TransitionKind::CircleOpen => "circle open",
        TransitionKind::CircleClose => "circle close",
        TransitionKind::CircleCrop => "circle crop",
        TransitionKind::RectCrop => "rect crop",
        TransitionKind::Distance => "distance",
        TransitionKind::Radial => "radial",
        TransitionKind::SmoothLeft => "smooth left",
        TransitionKind::SmoothRight => "smooth right",
        TransitionKind::SmoothUp => "smooth up",
        TransitionKind::SmoothDown => "smooth down",
        TransitionKind::VertOpen => "vertical open",
        TransitionKind::VertClose => "vertical close",
        TransitionKind::HorzOpen => "horizontal open",
        TransitionKind::HorzClose => "horizontal close",
        TransitionKind::Pixelize => "pixelize",
        TransitionKind::DiagTl => "diagonal tl",
        TransitionKind::DiagTr => "diagonal tr",
        TransitionKind::DiagBl => "diagonal bl",
        TransitionKind::DiagBr => "diagonal br",
        TransitionKind::HlSlice => "hl slice",
        TransitionKind::HrSlice => "hr slice",
        TransitionKind::VuSlice => "vu slice",
        TransitionKind::VdSlice => "vd slice",
        TransitionKind::FadeGrays => "fade grays",
        TransitionKind::WipeTl => "wipe tl",
        TransitionKind::WipeTr => "wipe tr",
        TransitionKind::WipeBl => "wipe bl",
        TransitionKind::WipeBr => "wipe br",
        TransitionKind::SqueezeH => "squeeze h",
        TransitionKind::SqueezeV => "squeeze v",
        TransitionKind::HBlur => "hblur",
    }
}

fn blend_mode_label(mode: BlendMode) -> &'static str {
    match mode {
        BlendMode::Normal => "normal",
        BlendMode::Add => "add",
        BlendMode::Multiply => "multiply",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::HardLight => "hard light",
        BlendMode::SoftLight => "soft light",
        BlendMode::Burn => "burn",
        BlendMode::Dodge => "dodge",
        BlendMode::Subtract => "subtract",
    }
}

fn easing_label(easing: Easing) -> &'static str {
    match easing {
        Easing::Linear => "linear",
        Easing::EaseIn => "ease in",
        Easing::EaseOut => "ease out",
        Easing::EaseInOut => "ease in/out",
        Easing::Bezier => "bezier",
        Easing::Hold => "hold",
    }
}

fn effect_string(effect: &Effect, key: &str, default: &str) -> String {
    effect
        .params
        .get(key)
        .and_then(|value| value.as_str())
        .unwrap_or(default)
        .to_owned()
}

fn effect_amount(effect: &Effect, key: &str, default: f64) -> f64 {
    effect
        .params
        .get(key)
        .and_then(|value| {
            value
                .as_f64()
                .or_else(|| value.as_i64().map(|v| v as f64))
                .or_else(|| value.as_u64().map(|v| v as f64))
        })
        .unwrap_or(default)
}

fn effect_label(kind: &EffectKind) -> &'static str {
    match kind {
        EffectKind::Brightness => "brightness",
        EffectKind::Contrast => "contrast",
        EffectKind::Saturation => "saturation",
        EffectKind::Gamma => "gamma",
        EffectKind::Temperature => "temperature",
        EffectKind::Tint => "tint",
        EffectKind::Blur => "blur",
        EffectKind::Sharpen => "sharpen",
        EffectKind::Grayscale => "grayscale",
        EffectKind::Sepia => "sepia",
        EffectKind::Invert => "invert",
        EffectKind::HueRotate => "hue rotate",
        EffectKind::Vignette => "vignette",
        EffectKind::Noise => "noise",
        EffectKind::Pixelate => "pixelate",
        EffectKind::Stabilize => "stabilize",
        EffectKind::MotionBlur => "motion blur",
        EffectKind::MotionInterpolate => "optical flow",
        EffectKind::Echo => "echo",
        EffectKind::Compressor => "compressor",
        EffectKind::Bass => "bass",
        EffectKind::Treble => "treble",
        EffectKind::LoudnessNormalize => "loudness normalize",
        EffectKind::NoiseReduction => "noise reduction",
        EffectKind::NoiseGate => "noise gate",
        EffectKind::Deesser => "deesser",
        EffectKind::VoiceEnhance => "voice enhance",
        EffectKind::PitchShift => "pitch shift",
        EffectKind::Reverb => "reverb",
        EffectKind::Chorus => "chorus",
        EffectKind::Flanger => "flanger",
        EffectKind::Tremolo => "tremolo",
        EffectKind::Vibrato => "vibrato",
        EffectKind::Distortion => "distortion",
        EffectKind::ParametricEq => "parametric eq",
        EffectKind::StereoWidth => "stereo width",
        EffectKind::ChannelMapping => "channel mapping",
        EffectKind::VideoDenoise => "video denoise",
        EffectKind::Curves => "curves",
        EffectKind::ColorBalance => "color balance",
        EffectKind::SelectiveColor => "selective color",
        EffectKind::CornerPin => "corner pin",
        EffectKind::ChromaticAberration => "chromatic aberration",
        EffectKind::Mirror => "mirror",
        EffectKind::LensDistortion => "lens distortion",
        EffectKind::SkinSmooth => "skin smooth",
        EffectKind::Amplify => "amplify",
        EffectKind::CameraShake => "camera shake",
        EffectKind::Emboss => "emboss",
        EffectKind::Scanlines => "scanlines",
        EffectKind::AudioEcho => "audio echo",
        EffectKind::Bitcrusher => "bitcrusher",
        EffectKind::Glitch => "glitch",
        EffectKind::Vhs => "vhs",
        EffectKind::OldFilm => "old film",
        EffectKind::EdgeDetect => "edge detect",
        EffectKind::Posterize => "posterize",
        EffectKind::FadeIn => "fade in",
        EffectKind::FadeOut => "fade out",
        EffectKind::ChromaKey => "chroma key",
        EffectKind::Lut => "lut",
        EffectKind::Levels => "levels",
        EffectKind::Vibrance => "vibrance",
        EffectKind::Dehaze => "dehaze",
        EffectKind::DropShadow => "drop shadow",
        EffectKind::CornerRadius => "corner radius",
        EffectKind::LiftGammaGain => "color wheels",
        EffectKind::Stroke => "stroke",
        EffectKind::VocalRemoval => "vocal removal",
        EffectKind::VocalIsolation => "vocal isolation",
        EffectKind::Deinterlace => "deinterlace",
        EffectKind::Deflicker => "deflicker",
        EffectKind::Custom(_) => "custom",
    }
}

fn make_effect(kind: EffectKind) -> Effect {
    let params = match kind {
        EffectKind::Brightness => json!({"amount": 0.0}),
        EffectKind::Contrast | EffectKind::Saturation | EffectKind::Gamma => {
            json!({"amount": 1.0})
        }
        EffectKind::Temperature => json!({"kelvin": 6500.0, "mix": 1.0}),
        EffectKind::Tint => json!({"color": "#ffffff"}),
        EffectKind::Blur => json!({"sigma": 2.0}),
        EffectKind::Sharpen => json!({"amount": 1.0}),
        EffectKind::HueRotate => json!({"degrees": 90.0}),
        EffectKind::Vignette => json!({"angle": 0.7}),
        EffectKind::Noise => json!({"strength": 10.0}),
        EffectKind::Pixelate => json!({"size": 8.0}),
        EffectKind::Stabilize => json!({"range": 16.0}),
        EffectKind::MotionBlur => json!({"frames": 3.0}),
        EffectKind::Lut => json!({"path": ""}),
        EffectKind::Echo => json!({"delay": 120.0, "decay": 0.35}),
        EffectKind::Compressor => {
            json!({"threshold": 0.3, "ratio": 4.0, "attack": 20.0, "release": 250.0})
        }
        EffectKind::Bass => json!({"gain": 0.0, "frequency": 100.0}),
        EffectKind::Treble => json!({"gain": 0.0, "frequency": 3000.0}),
        EffectKind::NoiseReduction => json!({"amount": 12.0}),
        EffectKind::NoiseGate => json!({"threshold": 0.02, "attack": 12.0, "release": 120.0}),
        EffectKind::Deesser => json!({"intensity": 0.45, "frequency": 6000.0}),
        EffectKind::VoiceEnhance => json!({"amount": 0.6}),
        EffectKind::PitchShift => json!({"semitones": 0.0}),
        EffectKind::Reverb => json!({"room": 0.45, "wet": 0.3}),
        EffectKind::Chorus => json!({"depth": 0.4, "speed": 0.6}),
        EffectKind::Flanger => json!({"depth": 2.0, "speed": 0.5, "feedback": 35.0}),
        EffectKind::Tremolo => json!({"frequency": 5.0, "depth": 0.5}),
        EffectKind::Vibrato => json!({"frequency": 5.0, "depth": 0.4}),
        EffectKind::Distortion => json!({"drive": 1.5, "threshold": 0.65}),
        EffectKind::ParametricEq => json!({"frequency": 1000.0, "gain": 0.0, "width": 1.0}),
        EffectKind::StereoWidth => {
            json!({"delay": 20.0, "feedback": 0.3, "crossfeed": 0.3, "drymix": 0.8})
        }
        EffectKind::VideoDenoise => json!({"strength": 4.0}),
        EffectKind::Curves => json!({"shadows": 0.0, "midtones": 0.0, "highlights": 0.0}),
        EffectKind::ColorBalance => {
            json!({"tone": "midtones", "red": 0.0, "green": 0.0, "blue": 0.0})
        }
        EffectKind::SelectiveColor => {
            json!({"range": "reds", "cyan": 0.0, "magenta": 0.0, "yellow": 0.0, "black": 0.0})
        }
        EffectKind::CornerPin => {
            json!({"x0": 0.0, "y0": 0.0, "x1": 1.0, "y1": 0.0, "x2": 0.0, "y2": 1.0, "x3": 1.0, "y3": 1.0})
        }
        EffectKind::ChromaticAberration => json!({"horizontal": 2.0, "vertical": 0.0}),
        EffectKind::Mirror => json!({"mode": "horizontal"}),
        EffectKind::LensDistortion => json!({"k1": 0.0, "k2": 0.0}),
        EffectKind::SkinSmooth => json!({"radius": 1.6, "strength": 0.65, "threshold": 8.0}),
        EffectKind::Amplify => json!({"radius": 2.0, "factor": 2.0}),
        EffectKind::CameraShake => json!({"amount": 0.5}),
        EffectKind::Emboss => json!({"amount": 1.0}),
        EffectKind::Scanlines => json!({"amount": 0.4}),
        EffectKind::AudioEcho => json!({"delay": 180.0, "decay": 0.4, "wet": 0.5}),
        EffectKind::Bitcrusher => json!({"bits": 6.0}),
        EffectKind::EdgeDetect => json!({"low": 0.1, "high": 0.4}),
        EffectKind::Posterize => json!({"colors": 8.0}),
        EffectKind::ChromaKey => {
            json!({"color": "green", "similarity": 0.3, "blend": 0.1, "spill": 0.5})
        }
        _ => json!({}),
    };
    Effect {
        id: unique_id("effect"),
        kind,
        enabled: true,
        params,
    }
}

fn find_free_start(track: &Track, desired: f64, duration: f64) -> f64 {
    let mut start = desired.max(0.0);
    loop {
        let end = start + duration;
        if let Some(conflict) = track
            .clips
            .iter()
            .find(|clip| start < clip.end() && end > clip.timeline_start)
        {
            start = conflict.end();
        } else {
            return start;
        }
    }
}

fn desired_kind_label(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Audio => "audio",
        TrackKind::Video => "video",
        TrackKind::Text => "text",
        TrackKind::Sticker => "sticker",
        TrackKind::Adjustment => "adjustment",
    }
}

fn unique_id(prefix: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{nanos}-{sequence}")
}

#[allow(clippy::too_many_arguments)]
fn draw_timeline(
    ui: &mut egui::Ui,
    project: &Project,
    playhead: &mut f64,
    selected_clip: &mut Option<String>,
    selected_clips: &mut Vec<String>,
    waveforms: &HashMap<String, Vec<f64>>,
    thumbnails: &HashMap<String, egui::TextureHandle>,
    timeline_zoom: &mut f64,
    timeline_view_start: &mut f64,
    snapping_enabled: bool,
    export_range: Option<(f64, f64)>,
) -> Vec<Command> {
    let available = ui.available_size();
    let timeline_height = 45.0
        + project
            .tracks
            .iter()
            .map(|track| track.height.max(28.0) as f32 + 8.0)
            .sum::<f32>();
    let desired = Vec2::new(available.x, timeline_height.max(150.0));
    let (rect, _timeline_frame_response) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 12.0, Color32::from_rgb(3, 4, 4));
    let mut commands = Vec::new();
    let duration = project.duration().max(1.0);
    let content_left = rect.left() + 200.0;
    let content_width = (rect.width() - 210.0).max(1.0);
    *timeline_zoom = timeline_zoom.clamp(1.0, 24.0);
    let visible_duration = (duration / *timeline_zoom).max(0.05);
    let max_view_start = (duration - visible_duration).max(0.0);
    *timeline_view_start = timeline_view_start.clamp(0.0, max_view_start);
    if rect.contains(
        ui.ctx()
            .input(|input| input.pointer.hover_pos().unwrap_or_default()),
    ) {
        let scroll_x = ui.ctx().input(|input| {
            input.smooth_scroll_delta.x + input.raw_scroll_delta.x + input.smooth_scroll_delta.y
        });
        if scroll_x.abs() > 0.01 {
            let pixels_per_second_now = content_width / visible_duration as f32;
            *timeline_view_start = (*timeline_view_start
                + f64::from(scroll_x) / f64::from(pixels_per_second_now.max(1.0)))
            .clamp(0.0, max_view_start);
        }
    }
    let view_start = *timeline_view_start;
    let x_for_time =
        |time: f64| content_left + ((time - view_start) / visible_duration) as f32 * content_width;
    let pixels_per_second = content_width / visible_duration as f32;
    let lane_gap = 8.0f32;

    let ruler_rect = Rect::from_min_size(
        Pos2::new(content_left, rect.top() + 4.0),
        Vec2::new(content_width, 20.0),
    );
    let ruler_response = ui.interact(
        ruler_rect,
        ui.id().with("timeline-ruler"),
        egui::Sense::click_and_drag(),
    );
    if ruler_response.clicked() || ruler_response.dragged() {
        if let Some(position) = ruler_response.interact_pointer_pos() {
            *playhead = (view_start
                + ((position.x - content_left) / content_width) as f64 * visible_duration)
                .clamp(0.0, duration);
        }
    }
    if ruler_response.double_clicked() {
        commands.push(Command::AddMarker {
            marker: Marker {
                id: unique_id("marker"),
                name: format!("M{}", project.markers.len() + 1),
                time: *playhead,
                color: "orange".into(),
            },
        });
    }

    let mut snap_points = vec![0.0, duration, *playhead];
    snap_points.extend(project.markers.iter().map(|marker| marker.time));
    for snap_track in &project.tracks {
        for snap_clip in &snap_track.clips {
            snap_points.push(snap_clip.timeline_start);
            snap_points.push(snap_clip.end());
        }
    }
    if !snapping_enabled {
        snap_points.clear();
    }
    snap_points.sort_by(|left, right| left.total_cmp(right));
    snap_points.dedup_by(|left, right| (*left - *right).abs() < 0.000_001);

    let target_tick_seconds = visible_duration / 8.0;
    let tick_step = [
        0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0,
    ]
    .into_iter()
    .find(|step| *step >= target_tick_seconds)
    .unwrap_or(600.0);
    let first_tick = (view_start / tick_step).ceil() * tick_step;
    let mut tick = first_tick;
    while tick <= view_start + visible_duration + 0.000_001 {
        let x = x_for_time(tick);
        painter.line_segment(
            [
                Pos2::new(x, ruler_rect.top()),
                Pos2::new(x, rect.bottom() - 8.0),
            ],
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(120, 125, 140, 60)),
        );
        painter.text(
            Pos2::new(x + 3.0, ruler_rect.top() + 2.0),
            egui::Align2::LEFT_TOP,
            format_timecode(tick, project.frame_rate),
            egui::FontId::proportional(10.0),
            Color32::from_gray(180),
        );
        tick += tick_step;
    }

    for marker in &project.markers {
        let x = x_for_time(marker.time);
        painter.line_segment(
            [
                Pos2::new(x, ruler_rect.top()),
                Pos2::new(x, rect.bottom() - 8.0),
            ],
            Stroke::new(1.5_f32, Color32::from_rgb(255, 165, 40)),
        );
        painter.text(
            Pos2::new(x + 3.0, ruler_rect.bottom() - 3.0),
            egui::Align2::LEFT_BOTTOM,
            &marker.name,
            egui::FontId::proportional(10.0),
            Color32::from_rgb(255, 190, 80),
        );
    }

    if let Some((range_start, range_end)) = export_range {
        let start_x = x_for_time(range_start.max(view_start));
        let end_x = x_for_time(range_end.min(view_start + visible_duration));
        if end_x > start_x {
            let range_rect = Rect::from_min_max(
                Pos2::new(start_x, ruler_rect.bottom()),
                Pos2::new(end_x, rect.bottom() - 8.0),
            );
            painter.rect_filled(
                range_rect,
                0.0,
                Color32::from_rgba_unmultiplied(86, 218, 128, 20),
            );
            painter.rect_stroke(
                range_rect,
                0.0,
                Stroke::new(1.0_f32, Color32::from_rgb(18, 92, 48)),
                egui::StrokeKind::Inside,
            );
        }
    }

    let track_ids = project
        .tracks
        .iter()
        .map(|track| track.id.clone())
        .collect::<Vec<_>>();

    let mut lane_top = rect.top() + 30.0;
    for (track_index, track) in project.tracks.iter().enumerate() {
        let row_height = track.height.clamp(28.0, 160.0) as f32;
        let top = lane_top;
        lane_top += row_height + lane_gap;
        let lane = Rect::from_min_size(
            Pos2::new(content_left, top),
            Vec2::new(content_width, row_height),
        );
        painter.rect_filled(lane, 10.0, Color32::from_rgb(10, 11, 12));
        painter.text(
            Pos2::new(rect.left() + 8.0, top + 2.0),
            egui::Align2::LEFT_TOP,
            format!("{} [{}]", track.name, track.clips.len()),
            egui::FontId::proportional(13.0),
            if track.muted {
                Color32::from_gray(110)
            } else {
                Color32::from_gray(226)
            },
        );
        let mute_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 8.0, top + 24.0),
            Vec2::new(36.0, 14.0),
        );
        let lock_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 48.0, top + 24.0),
            Vec2::new(36.0, 14.0),
        );
        let visible_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 88.0, top + 24.0),
            Vec2::new(12.0, 14.0),
        );
        let mute_response = ui.interact(
            mute_rect,
            ui.id().with(("track-mute", &track.id)),
            egui::Sense::click(),
        );
        let lock_response = ui.interact(
            lock_rect,
            ui.id().with(("track-lock", &track.id)),
            egui::Sense::click(),
        );
        let z_down_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 104.0, top + 24.0),
            Vec2::new(24.0, 14.0),
        );
        let z_up_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 132.0, top + 24.0),
            Vec2::new(24.0, 14.0),
        );
        let remove_track_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 160.0, top + 24.0),
            Vec2::new(24.0, 14.0),
        );
        let z_down_response = ui.interact(
            z_down_rect,
            ui.id().with(("track-z-down", &track.id)),
            egui::Sense::click(),
        );
        let z_up_response = ui.interact(
            z_up_rect,
            ui.id().with(("track-z-up", &track.id)),
            egui::Sense::click(),
        );
        let remove_track_response = ui.interact(
            remove_track_rect,
            ui.id().with(("track-remove", &track.id)),
            egui::Sense::click(),
        );
        painter.rect_filled(
            mute_rect,
            2.0,
            if track.muted {
                Color32::from_rgb(150, 70, 70)
            } else {
                Color32::from_rgb(18, 21, 22)
            },
        );
        painter.rect_filled(
            lock_rect,
            2.0,
            if track.locked {
                Color32::from_rgb(150, 110, 50)
            } else {
                Color32::from_rgb(18, 21, 22)
            },
        );
        painter.rect_filled(z_down_rect, 8.0, Color32::from_rgb(18, 21, 22));
        painter.rect_filled(z_up_rect, 8.0, Color32::from_rgb(18, 21, 22));
        painter.text(
            z_down_rect.center(),
            egui::Align2::CENTER_CENTER,
            "z-",
            egui::FontId::proportional(10.0),
            Color32::from_gray(226),
        );
        painter.text(
            z_up_rect.center(),
            egui::Align2::CENTER_CENTER,
            "z+",
            egui::FontId::proportional(10.0),
            Color32::from_gray(226),
        );
        painter.rect_filled(remove_track_rect, 8.0, Color32::from_rgb(110, 50, 50));
        painter.text(
            remove_track_rect.center(),
            egui::Align2::CENTER_CENTER,
            "x",
            egui::FontId::proportional(10.0),
            Color32::from_gray(226),
        );
        painter.text(
            mute_rect.center(),
            egui::Align2::CENTER_CENTER,
            if track.muted { "muted" } else { "mute" },
            egui::FontId::proportional(10.0),
            Color32::from_gray(226),
        );
        painter.text(
            lock_rect.center(),
            egui::Align2::CENTER_CENTER,
            if track.locked { "locked" } else { "lock" },
            egui::FontId::proportional(10.0),
            Color32::from_gray(226),
        );
        if mute_response.clicked() {
            commands.push(Command::SetTrackMuted {
                track_id: track.id.clone(),
                muted: !track.muted,
            });
        }
        let visible_response = ui.interact(
            visible_rect,
            ui.id().with(("track-visible", &track.id)),
            egui::Sense::click(),
        );
        if visible_response.clicked() {
            commands.push(Command::SetTrackVisible {
                track_id: track.id.clone(),
                visible: !track.visible,
            });
        }
        painter.rect_filled(
            visible_rect,
            2.0,
            if track.visible {
                Color32::from_rgb(18, 21, 22)
            } else {
                Color32::from_rgb(120, 60, 110)
            },
        );
        painter.text(
            visible_rect.center(),
            egui::Align2::CENTER_CENTER,
            "v",
            egui::FontId::proportional(10.0),
            Color32::from_gray(226),
        );
        if lock_response.clicked() {
            commands.push(Command::SetTrackLocked {
                track_id: track.id.clone(),
                locked: !track.locked,
            });
        }
        if z_down_response.clicked() && track_index > 0 {
            commands.push(Command::MoveTrack {
                track_id: track.id.clone(),
                new_index: track_index - 1,
            });
        }
        if z_up_response.clicked() && track_index + 1 < project.tracks.len() {
            commands.push(Command::MoveTrack {
                track_id: track.id.clone(),
                new_index: track_index + 1,
            });
        }
        if remove_track_response.clicked() {
            commands.push(Command::RemoveTrack {
                track_id: track.id.clone(),
            });
        }
        for clip in &track.clips {
            if let Some(command) = draw_clip(
                &painter,
                ui,
                project,
                &track.id,
                clip,
                x_for_time,
                pixels_per_second,
                top,
                row_height,
                selected_clip,
                selected_clips,
                waveforms.get(&clip.asset.path),
                thumbnails,
                &snap_points,
                &track_ids,
            ) {
                commands.push(command);
            }
        }
    }

    let playhead_x = x_for_time(*playhead);
    painter.line_segment(
        [
            Pos2::new(playhead_x, rect.top() + 20.0),
            Pos2::new(playhead_x, rect.bottom() - 8.0),
        ],
        Stroke::new(2.0_f32, Color32::from_rgb(255, 80, 80)),
    );
    commands
}

#[allow(clippy::too_many_arguments)]
fn draw_clip(
    painter: &egui::Painter,
    ui: &mut egui::Ui,
    project: &Project,
    track_id: &str,
    clip: &Clip,
    x_for_time: impl Fn(f64) -> f32,
    pixels_per_second: f32,
    top: f32,
    row_height: f32,
    selected_clip: &mut Option<String>,
    selected_clips: &mut Vec<String>,
    waveform: Option<&Vec<f64>>,
    thumbnails: &HashMap<String, egui::TextureHandle>,
    snap_points: &[f64],
    track_ids: &[String],
) -> Option<Command> {
    let left = x_for_time(clip.timeline_start);
    let right = x_for_time(clip.end());
    let base_rect = Rect::from_min_max(
        Pos2::new(left, top + 3.0),
        Pos2::new(right.max(left + 8.0), top + row_height - 3.0),
    );
    let handle_width = 20.0f32;
    let body_rect = Rect::from_min_max(
        Pos2::new(base_rect.left() + handle_width, base_rect.top()),
        Pos2::new(base_rect.right() - handle_width, base_rect.bottom()),
    );
    let response = ui.interact(
        body_rect,
        ui.id().with(("clip", &clip.id)),
        egui::Sense::click_and_drag(),
    );
    let (body_drag_delta, body_total_drag, body_drag_y, body_total_drag_y) =
        accumulated_drag(ui, &response, "clip-drag-origin", &clip.id);

    let left_handle_rect = Rect::from_min_max(
        base_rect.left_top(),
        Pos2::new(base_rect.left() + handle_width, base_rect.bottom()),
    );
    let right_handle_rect = Rect::from_min_max(
        Pos2::new(base_rect.right() - handle_width, base_rect.top()),
        base_rect.right_bottom(),
    );
    let left_response = ui.interact(
        left_handle_rect,
        ui.id().with(("clip-left-handle", &clip.id)),
        egui::Sense::click_and_drag(),
    );
    let right_response = ui.interact(
        right_handle_rect,
        ui.id().with(("clip-right-handle", &clip.id)),
        egui::Sense::click_and_drag(),
    );
    let (left_handle_delta, left_total_drag, _, _) =
        accumulated_drag(ui, &left_response, "clip-left-origin", &clip.id);
    let (right_handle_delta, right_total_drag, _, _) =
        accumulated_drag(ui, &right_response, "clip-right-origin", &clip.id);

    let mut clip_rect = base_rect.translate(Vec2::new(body_drag_delta, body_drag_y));
    if left_response.dragged() {
        clip_rect = Rect::from_min_max(
            Pos2::new(
                (base_rect.left() + left_handle_delta).min(base_rect.right() - 8.0),
                base_rect.top(),
            ),
            base_rect.right_bottom(),
        );
    }
    if right_response.dragged() {
        clip_rect = Rect::from_min_max(
            clip_rect.left_top(),
            Pos2::new(
                (base_rect.right() + right_handle_delta).max(base_rect.left() + 8.0),
                base_rect.bottom(),
            ),
        );
    }
    let selected = selected_clip.as_deref() == Some(clip.id.as_str())
        || selected_clips.iter().any(|id| id == &clip.id);
    let fill = if !clip.enabled {
        Color32::from_rgb(55, 58, 64)
    } else if selected {
        Color32::from_rgb(18, 92, 48)
    } else {
        clip_color(clip.color.as_deref())
    };
    painter.rect_filled(clip_rect, 10.0, fill);
    let strip_rect = clip_rect.shrink2(Vec2::new(2.0, 2.0));
    let cell_width = strip_rect.width() / THUMBNAILS_PER_CLIP as f32;
    for thumbnail_index in 0..THUMBNAILS_PER_CLIP {
        if let Some(texture) = thumbnails.get(&thumbnail_key(clip, thumbnail_index)) {
            let left = strip_rect.left() + cell_width * thumbnail_index as f32;
            let cell = Rect::from_min_max(
                Pos2::new(left, strip_rect.top()),
                Pos2::new(
                    if thumbnail_index + 1 == THUMBNAILS_PER_CLIP {
                        strip_rect.right()
                    } else {
                        left + cell_width
                    },
                    strip_rect.bottom(),
                ),
            );
            painter.image(
                texture.id(),
                cell,
                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                Color32::from_rgba_unmultiplied(255, 255, 255, 120),
            );
        }
    }
    if let Some(peaks) = waveform {
        if peaks.len() > 1 && clip_rect.width() > 8.0 {
            let middle = clip_rect.center().y;
            let max_peak = peaks.iter().copied().fold(0.001_f64, f64::max);
            let amplitude = ((clip_rect.height() * 0.38) / max_peak as f32).max(2.0);
            let step = (peaks.len() as f32 / clip_rect.width().max(1.0)).ceil() as usize;
            for index in (0..peaks.len()).step_by(step.max(1)) {
                let x =
                    clip_rect.left() + clip_rect.width() * index as f32 / (peaks.len() - 1) as f32;
                let half_height = (peaks[index] as f32 * amplitude).max(1.0);
                painter.line_segment(
                    [
                        Pos2::new(x, middle - half_height),
                        Pos2::new(x, middle + half_height),
                    ],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(87, 242, 135, 215)),
                );
            }
        }
    }
    painter.rect_stroke(
        clip_rect,
        3.0,
        Stroke::new(
            if selected { 2.0 } else { 1.0_f32 },
            if selected {
                Color32::from_gray(226)
            } else if clip.group_id.is_some() {
                Color32::from_rgb(190, 100, 255)
            } else {
                Color32::from_gray(90)
            },
        ),
        egui::StrokeKind::Inside,
    );
    painter.rect_filled(
        Rect::from_min_max(
            clip_rect.left_top(),
            Pos2::new(clip_rect.left() + handle_width, clip_rect.bottom()),
        ),
        2.0,
        Color32::from_rgb(38, 120, 68),
    );
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(clip_rect.right() - handle_width, clip_rect.top()),
            clip_rect.right_bottom(),
        ),
        2.0,
        Color32::from_rgb(38, 120, 68),
    );
    painter.text(
        clip_rect.left_top() + Vec2::new(5.0, 5.0),
        egui::Align2::LEFT_TOP,
        &clip.name,
        egui::FontId::proportional(12.0),
        Color32::from_gray(226),
    );
    if response.clicked() {
        let additive = ui.input(|input| input.modifiers.ctrl);
        if additive {
            if let Some(index) = selected_clips.iter().position(|id| id == &clip.id) {
                selected_clips.remove(index);
            } else {
                selected_clips.push(clip.id.clone());
            }
        } else {
            selected_clips.clear();
        }
        if let Some(group_id) = &clip.group_id {
            for grouped_clip in project
                .tracks
                .iter()
                .flat_map(|track| track.clips.iter())
                .filter(|candidate| candidate.group_id.as_ref() == Some(group_id))
            {
                if !selected_clips.iter().any(|id| id == &grouped_clip.id) {
                    selected_clips.push(grouped_clip.id.clone());
                }
            }
        }
        *selected_clip = Some(clip.id.clone());
    }
    if response.drag_stopped() {
        let delta_seconds = f64::from(body_total_drag / pixels_per_second.max(1.0));
        let mut new_start = (clip.timeline_start + delta_seconds).max(0.0);
        let snap_threshold = 10.0 / pixels_per_second.max(1.0) as f64;
        if let Some((_, snapped_start, _)) = snap_points
            .iter()
            .map(|point| {
                let by_start = ((new_start - point).abs(), *point, *point);
                let by_end = (
                    ((new_start + clip.duration) - point).abs(),
                    point - clip.duration,
                    *point,
                );
                if by_start.0 <= by_end.0 {
                    by_start
                } else {
                    by_end
                }
            })
            .filter(|(distance, _, point)| {
                *distance <= snap_threshold
                    && (*point - clip.timeline_start).abs() > 0.000_001
                    && (*point - clip.end()).abs() > 0.000_001
            })
            .min_by(|left, right| left.0.total_cmp(&right.0))
        {
            new_start = snapped_start.max(0.0);
        }
        new_start = quantize_to_frame(new_start, project.frame_rate);
        if (new_start - clip.timeline_start).abs() > 0.000_001 {
            let lane_step = row_height + 8.0;
            let current_index = track_ids
                .iter()
                .position(|candidate| candidate == track_id)
                .unwrap_or(0) as f32;
            let target_index = (current_index + body_total_drag_y / lane_step)
                .round()
                .clamp(0.0, track_ids.len().saturating_sub(1) as f32)
                as usize;
            if target_index == current_index as usize
                && selected_clips.len() > 1
                && selected_clips.iter().any(|id| id == &clip.id)
            {
                let delta = new_start - clip.timeline_start;
                let mut commands = Vec::new();
                for selected_id in selected_clips.iter() {
                    if let Some((selected_track, selected)) = project.find_clip(selected_id) {
                        commands.push(Command::MoveClip {
                            clip_id: selected_id.clone(),
                            target_track_id: selected_track.id.clone(),
                            new_start: (selected.timeline_start + delta).max(0.0),
                        });
                    }
                }
                if !commands.is_empty() {
                    return Some(Command::Batch { commands });
                }
            }
            return Some(Command::MoveClip {
                clip_id: clip.id.clone(),
                target_track_id: track_ids[target_index].clone(),
                new_start,
            });
        }
    }
    if left_response.drag_stopped() {
        let delta_seconds = f64::from(left_total_drag / pixels_per_second.max(1.0));
        let mut new_start = (clip.timeline_start + delta_seconds).clamp(0.0, clip.end() - 0.001);
        let snap_threshold = 10.0 / pixels_per_second.max(1.0) as f64;
        if let Some(point) = snap_points
            .iter()
            .filter(|point| (*point - new_start).abs() <= snap_threshold)
            .min_by(|left, right| {
                (*left - new_start)
                    .abs()
                    .total_cmp(&(*right - new_start).abs())
            })
        {
            new_start = (*point).clamp(0.0, clip.end() - 0.001);
        }
        new_start = quantize_to_frame(new_start, project.frame_rate);
        if (new_start - clip.timeline_start).abs() > 0.000_001 {
            return Some(Command::TrimClip {
                clip_id: clip.id.clone(),
                new_timeline_start: new_start,
                new_end: clip.end(),
            });
        }
    }
    if right_response.drag_stopped() {
        let delta_seconds = f64::from(right_total_drag / pixels_per_second.max(1.0));
        let mut new_end = (clip.end() + delta_seconds).max(clip.timeline_start + 0.001);
        let snap_threshold = 10.0 / pixels_per_second.max(1.0) as f64;
        if let Some(point) = snap_points
            .iter()
            .filter(|point| (*point - new_end).abs() <= snap_threshold)
            .min_by(|left, right| (*left - new_end).abs().total_cmp(&(*right - new_end).abs()))
        {
            new_end = (*point).max(clip.timeline_start + 0.001);
        }
        new_end = quantize_to_frame(new_end, project.frame_rate);
        if (new_end - clip.end()).abs() > 0.000_001 {
            let trim = Command::TrimClip {
                clip_id: clip.id.clone(),
                new_timeline_start: clip.timeline_start,
                new_end,
            };
            if ui.input(|input| input.modifiers.alt) {
                let delta = new_end - clip.end();
                let mut commands = vec![trim];
                if let Some((track, _)) = project.find_clip(&clip.id) {
                    for following in track.clips.iter().filter(|candidate| {
                        candidate.id != clip.id
                            && candidate.timeline_start >= clip.end() - 0.000_001
                    }) {
                        commands.push(Command::MoveClip {
                            clip_id: following.id.clone(),
                            target_track_id: track.id.clone(),
                            new_start: (following.timeline_start + delta).max(0.0),
                        });
                    }
                }
                return Some(Command::Batch { commands });
            }
            return Some(trim);
        }
    }
    None
}

const THUMBNAILS_PER_CLIP: usize = 3;

fn thumbnail_key(clip: &Clip, index: usize) -> String {
    let time =
        clip.source_in + clip.source_duration() * (index as f64 + 0.5) / THUMBNAILS_PER_CLIP as f64;
    format!("{}-{index}@{}", clip.id, (time * 1000.0).round() as u64)
}

fn cache_directory(kind: &str) -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".cache")
        .join("rustcut")
        .join(kind)
}

fn reverse_audio_cache_path(project: &Project) -> PathBuf {
    audio_cache_path(project, "out/.cache").with_extension("reverse.wav")
}

fn reverse_audio_file(input: &Path, output: &Path) -> Result<(), String> {
    if output.exists() {
        return Ok(());
    }
    let temporary = output.with_extension("reverse-tmp.wav");
    let status = ProcessCommand::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-i",
            &input.to_string_lossy(),
            "-af",
            "areverse",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&temporary)
        .status()
        .map_err(|error| error.to_string())?;
    if !status.success() {
        let _ = std::fs::remove_file(&temporary);
        return Err("ffmpeg areverse failed".into());
    }
    std::fs::rename(&temporary, output).map_err(|error| error.to_string())
}

#[allow(clippy::too_many_arguments)]
fn track_face_motion(
    clip: &Clip,
    frame_rate: f64,
    canvas_width: u32,
    canvas_height: u32,
    base_x: f64,
    base_y: f64,
    base_scale: f64,
    base_rotation: f64,
    invert: bool,
) -> Result<(Vec<KeyframeTrack>, f64), String> {
    let info = probe_media(&clip.asset.path).map_err(|error| error.to_string())?;
    let source_width = info.width.ok_or("video width unavailable")?;
    let source_height = info.height.ok_or("video height unavailable")?;
    let analysis_width = source_width.clamp(64, 320) & !1;
    let analysis_height = ((source_height as f64 * analysis_width as f64
        / source_width.max(1) as f64)
        .round() as u32)
        .max(64)
        & !1;
    let fps = frame_rate.clamp(4.0, 10.0);
    let duration = clip.source_duration().clamp(0.2, 20.0);
    let output = ProcessCommand::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            &format!("{:.6}", clip.source_in),
            "-t",
            &format!("{duration:.6}"),
            "-i",
            &clip.asset.path,
            "-vf",
            &format!(
                "{}scale={analysis_width}:-2,fps={fps:.3},format=gray",
                if clip.reverse { "reverse," } else { "" }
            ),
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let width = analysis_width as usize;
    let height = analysis_height as usize;
    let frame_size = width * height;
    let frame_count = output.stdout.len() / frame_size;
    if frame_count < 2 {
        return Err("not enough frames decoded for face tracking".into());
    }
    let model_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/assets/seeta_fd_frontal_v1.0.bin"
    );
    let mut detector = rustface::create_detector(model_path)
        .map_err(|error| format!("face detector model failed: {error}"))?;
    detector.set_min_face_size(20);
    detector.set_score_thresh(1.6);
    detector.set_pyramid_scale_factor(0.8);
    detector.set_slide_window_step(4, 4);

    let mut detections = Vec::with_capacity(frame_count);
    for frame_index in 0..frame_count {
        let offset = frame_index * frame_size;
        let image = rustface::ImageData::new(
            &output.stdout[offset..offset + frame_size],
            analysis_width,
            analysis_height,
        );
        let mut faces = detector
            .detect(&image)
            .into_iter()
            .map(|face| {
                let bbox = face.bbox();
                (
                    bbox.x() as f64 + bbox.width() as f64 / 2.0,
                    bbox.y() as f64 + bbox.height() as f64 / 2.0,
                    bbox.width() as f64,
                    face.score(),
                )
            })
            .collect::<Vec<_>>();
        faces.sort_by(|left, right| right.3.total_cmp(&left.3));
        detections.push(faces);
    }
    let Some(initial_face) = detections
        .iter()
        .flatten()
        .max_by(|left, right| (left.2 * left.3.max(0.1)).total_cmp(&(right.2 * right.3.max(0.1))))
        .copied()
    else {
        return Err("no frontal face detected in the clip".into());
    };
    let initial_x = initial_face.0;
    let initial_y = initial_face.1;
    let initial_size = initial_face.2.max(1.0);
    let mut smooth_x = initial_x;
    let mut smooth_y = initial_y;
    let mut smooth_size = initial_size;
    let mut velocity_x = 0.0;
    let mut velocity_y = 0.0;
    let mut x_points = Vec::new();
    let mut y_points = Vec::new();
    let mut scale_x_points = Vec::new();
    let mut scale_y_points = Vec::new();
    let mut rotation_points = Vec::new();
    let mut confidence_total = 0.0;
    let mut confidence_count = 0usize;
    let x_scale = canvas_width as f64 / width as f64;
    let y_scale = canvas_height as f64 / height as f64;

    for (frame_index, faces) in detections.iter().enumerate() {
        let predicted_x = smooth_x + velocity_x;
        let predicted_y = smooth_y + velocity_y;
        let best = faces
            .iter()
            .copied()
            .filter(|face| face.3 >= 1.6)
            .min_by(|left, right| {
                let left_distance =
                    (left.0 - predicted_x).powi(2) + (left.1 - predicted_y).powi(2) - left.2 * 2.0;
                let right_distance = (right.0 - predicted_x).powi(2)
                    + (right.1 - predicted_y).powi(2)
                    - right.2 * 2.0;
                left_distance.total_cmp(&right_distance)
            });
        let confidence = if let Some(face) = best {
            let score_confidence = (face.3 / (face.3 + 3.0)).clamp(0.0, 1.0);
            let previous_x = smooth_x;
            let previous_y = smooth_y;
            smooth_x = smooth_x * 0.45 + face.0 * 0.55;
            smooth_y = smooth_y * 0.45 + face.1 * 0.55;
            smooth_size = (smooth_size * 0.7 + face.2.max(1.0) * 0.3).max(1.0);
            velocity_x = velocity_x * 0.45 + (smooth_x - previous_x) * 0.55;
            velocity_y = velocity_y * 0.45 + (smooth_y - previous_y) * 0.55;
            score_confidence
        } else {
            smooth_x += velocity_x;
            smooth_y += velocity_y;
            velocity_x *= 0.82;
            velocity_y *= 0.82;
            0.0
        };
        confidence_total += confidence;
        confidence_count += 1;
        if frame_index % 2 == 0 || frame_index + 1 == frame_count {
            let time = (frame_index as f64 / fps / clip.speed.max(0.000_001)).min(clip.duration);
            let dx = (smooth_x - initial_x) * x_scale;
            let dy = (smooth_y - initial_y) * y_scale;
            let direction = if invert { -1.0 } else { 1.0 };
            x_points.push(Keyframe {
                time,
                value: base_x + direction * dx,
                easing: Easing::Linear,
                bezier: None,
            });
            y_points.push(Keyframe {
                time,
                value: base_y + direction * dy,
                easing: Easing::Linear,
                bezier: None,
            });
            let size_ratio = (smooth_size / initial_size).clamp(0.5, 2.0);
            let scale_factor = if invert {
                1.0 / size_ratio.max(0.1)
            } else {
                size_ratio
            };
            scale_x_points.push(Keyframe {
                time,
                value: base_scale * scale_factor,
                easing: Easing::Linear,
                bezier: None,
            });
            scale_y_points.push(Keyframe {
                time,
                value: base_scale * scale_factor,
                easing: Easing::Linear,
                bezier: None,
            });
            rotation_points.push(Keyframe {
                time,
                value: base_rotation,
                easing: Easing::Linear,
                bezier: None,
            });
        }
    }
    Ok((
        vec![
            KeyframeTrack {
                property: "transform.x".into(),
                points: x_points,
            },
            KeyframeTrack {
                property: "transform.y".into(),
                points: y_points,
            },
            KeyframeTrack {
                property: "transform.scale_x".into(),
                points: scale_x_points,
            },
            KeyframeTrack {
                property: "transform.scale_y".into(),
                points: scale_y_points,
            },
            KeyframeTrack {
                property: "transform.rotation_degrees".into(),
                points: rotation_points,
            },
        ],
        confidence_total / confidence_count.max(1) as f64,
    ))
}

#[allow(clippy::too_many_arguments)]
fn track_center_motion(
    clip: &Clip,
    frame_rate: f64,
    canvas_width: u32,
    canvas_height: u32,
    center: Option<(f64, f64)>,
    base_x: f64,
    base_y: f64,
    base_scale: f64,
    base_rotation: f64,
    invert: bool,
) -> Result<(Vec<KeyframeTrack>, f64), String> {
    let info = probe_media(&clip.asset.path).map_err(|error| error.to_string())?;
    let source_width = info.width.ok_or("video width unavailable")?;
    let source_height = info.height.ok_or("video height unavailable")?;
    let analysis_width = source_width.clamp(32, 320) & !1;
    let analysis_height = ((source_height as f64 * analysis_width as f64
        / source_width.max(1) as f64)
        .round() as u32)
        .max(32)
        & !1;
    if analysis_width < 64 || analysis_height < 64 {
        return Err("video is too small for template tracking".into());
    }
    let fps = frame_rate.clamp(4.0, 12.0);
    let duration = clip.source_duration().clamp(0.2, 20.0);
    let output = ProcessCommand::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            &format!("{:.6}", clip.source_in),
            "-t",
            &format!("{duration:.6}"),
            "-i",
            &clip.asset.path,
            "-vf",
            &format!(
                "{}scale={analysis_width}:-2,fps={fps:.3},format=gray",
                if clip.reverse { "reverse," } else { "" }
            ),
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let width = analysis_width as usize;
    let height = analysis_height as usize;
    let frame_size = width * height;
    let frame_count = output.stdout.len() / frame_size;
    if frame_count < 2 {
        return Err("not enough frames decoded for tracking".into());
    }
    let frames = &output.stdout[..frame_count * frame_size];
    let template_size = (24usize).min(width / 4).min(height / 4).max(8);
    let center_x = center
        .map(|(x, _)| x.clamp(0.05, 0.95) * width as f64)
        .unwrap_or(width as f64 / 2.0);
    let center_y = center
        .map(|(_, y)| y.clamp(0.05, 0.95) * height as f64)
        .unwrap_or(height as f64 / 2.0);
    let start_x = (center_x.round() as usize).saturating_sub(template_size / 2);
    let start_y = (center_y.round() as usize).saturating_sub(template_size / 2);
    let template_mean = {
        let mut sum = 0usize;
        let mut count = 0usize;
        for y in start_y..start_y + template_size {
            for x in start_x..start_x + template_size {
                sum += frames[y * width + x] as usize;
                count += 1;
            }
        }
        sum as f64 / count.max(1) as f64
    };
    let mut variance = 0.0;
    for y in start_y..start_y + template_size {
        for x in start_x..start_x + template_size {
            let delta = frames[y * width + x] as f64 - template_mean;
            variance += delta * delta;
        }
    }
    variance /= (template_size * template_size) as f64;
    if variance < 20.0 {
        return Err("center template has too little texture".into());
    }

    let mut template_values = Vec::new();
    for ty in (0..template_size).step_by(2) {
        for tx in (0..template_size).step_by(2) {
            template_values.push(frames[(start_y + ty) * width + start_x + tx] as f64);
        }
    }
    let mut template_sample_mean = {
        let mut sum = 0.0;
        let mut count = 0usize;
        for ty in (0..template_size).step_by(2) {
            for tx in (0..template_size).step_by(2) {
                sum += frames[(start_y + ty) * width + start_x + tx] as f64;
                count += 1;
            }
        }
        sum / count.max(1) as f64
    };
    let mut template_sample_energy = {
        let mut sum = 0.0;
        for ty in (0..template_size).step_by(2) {
            for tx in (0..template_size).step_by(2) {
                let value =
                    frames[(start_y + ty) * width + start_x + tx] as f64 - template_sample_mean;
                sum += value * value;
            }
        }
        sum.max(0.000_001)
    };
    let mut radius = 12isize;
    let mut smooth_x = center_x;
    let mut smooth_y = center_y;
    let mut smooth_scale = 1.0f64;
    let mut smooth_rotation = 0.0f64;
    let mut velocity_x = 0.0f64;
    let mut velocity_y = 0.0f64;
    let mut x_points = Vec::new();
    let mut y_points = Vec::new();
    let mut scale_x_points = Vec::new();
    let mut scale_y_points = Vec::new();
    let mut rotation_points = Vec::new();
    let mut confidence_total = 0.0;
    let mut confidence_count = 0usize;
    let mut frame_confidences = Vec::new();
    let x_scale = canvas_width as f64 / width as f64;
    let y_scale = canvas_height as f64 / height as f64;
    for frame_index in 0..frame_count {
        if frame_index == 0 {
            frame_confidences.push(1.0);
        }
        if frame_index > 0 {
            let frame_offset = frame_index * frame_size;
            let guess_x = (smooth_x + velocity_x).round() as isize;
            let guess_y = (smooth_y + velocity_y).round() as isize;
            let previous_x = smooth_x;
            let previous_y = smooth_y;
            let mut best_x = guess_x;
            let mut best_y = guess_y;
            let mut best_scale = smooth_scale;
            let mut best_error = f64::MAX;
            for scale in [0.92f64, 1.0, 1.08] {
                let scaled_size = ((template_size as f64) * scale).round().max(6.0) as usize;
                for candidate_y in (guess_y - radius)..=(guess_y + radius) {
                    for candidate_x in (guess_x - radius)..=(guess_x + radius) {
                        let origin_x = candidate_x - scaled_size as isize / 2;
                        let origin_y = candidate_y - scaled_size as isize / 2;
                        if origin_x < 0
                            || origin_y < 0
                            || origin_x + scaled_size as isize > width as isize
                            || origin_y + scaled_size as isize > height as isize
                        {
                            continue;
                        }
                        let origin_x = origin_x as usize;
                        let origin_y = origin_y as usize;
                        let sample_at = |tx: usize, ty: usize| {
                            let sample_x = origin_x + ((tx as f64) * scale).round() as usize;
                            let sample_y = origin_y + ((ty as f64) * scale).round() as usize;
                            frames[frame_offset
                                + sample_y.min(height - 1) * width
                                + sample_x.min(width - 1)] as f64
                        };
                        let mut candidate_sum = 0.0;
                        let mut sample_count = 0usize;
                        for ty in (0..template_size).step_by(2) {
                            for tx in (0..template_size).step_by(2) {
                                candidate_sum += sample_at(tx, ty);
                                sample_count += 1;
                            }
                        }
                        let candidate_mean = candidate_sum / sample_count.max(1) as f64;
                        let mut dot = 0.0;
                        let mut candidate_energy = 0.0;
                        let mut sample_index = 0usize;
                        for ty in (0..template_size).step_by(2) {
                            for tx in (0..template_size).step_by(2) {
                                let template_value =
                                    template_values[sample_index] - template_sample_mean;
                                sample_index += 1;
                                let candidate_value = sample_at(tx, ty) - candidate_mean;
                                dot += template_value * candidate_value;
                                candidate_energy += candidate_value * candidate_value;
                            }
                        }
                        let correlation =
                            dot / (template_sample_energy * candidate_energy.max(0.000_001)).sqrt();
                        let error = 1.0 - correlation;
                        if error < best_error {
                            best_error = error;
                            best_x = candidate_x;
                            best_y = candidate_y;
                            best_scale = scale;
                        }
                    }
                }
            }
            let mut best_rotation = smooth_rotation;
            let half = template_size as f64 / 2.0;
            for degrees in [-8.0f64, 0.0, 8.0] {
                let rotation = (smooth_rotation + degrees).to_radians();
                let cos = rotation.cos();
                let sin = rotation.sin();
                let sample_at = |tx: usize, ty: usize| {
                    let local_x = (tx as f64 - half) * best_scale;
                    let local_y = (ty as f64 - half) * best_scale;
                    let sample_x = best_x as f64 + local_x * cos - local_y * sin;
                    let sample_y = best_y as f64 + local_x * sin + local_y * cos;
                    frames[frame_offset
                        + (sample_y.round() as usize).min(height - 1) * width
                        + (sample_x.round() as usize).min(width - 1)] as f64
                };
                let mut candidate_sum = 0.0;
                let mut sample_count = 0usize;
                for ty in (0..template_size).step_by(2) {
                    for tx in (0..template_size).step_by(2) {
                        candidate_sum += sample_at(tx, ty);
                        sample_count += 1;
                    }
                }
                let candidate_mean = candidate_sum / sample_count.max(1) as f64;
                let mut dot = 0.0;
                let mut candidate_energy = 0.0;
                let mut sample_index = 0usize;
                for ty in (0..template_size).step_by(2) {
                    for tx in (0..template_size).step_by(2) {
                        let template_value = template_values[sample_index] - template_sample_mean;
                        sample_index += 1;
                        let candidate_value = sample_at(tx, ty) - candidate_mean;
                        dot += template_value * candidate_value;
                        candidate_energy += candidate_value * candidate_value;
                    }
                }
                let correlation =
                    dot / (template_sample_energy * candidate_energy.max(0.000_001)).sqrt();
                let error = 1.0 - correlation;
                if error < best_error {
                    best_error = error;
                    best_rotation = smooth_rotation + degrees;
                }
            }
            let confidence = 1.0 - best_error;
            if confidence >= 0.65 {
                let rotation = best_rotation.to_radians();
                let cos = rotation.cos();
                let sin = rotation.sin();
                let mut observed = Vec::with_capacity(template_values.len());
                for ty in (0..template_size).step_by(2) {
                    for tx in (0..template_size).step_by(2) {
                        let local_x = (tx as f64 - half) * best_scale;
                        let local_y = (ty as f64 - half) * best_scale;
                        let sample_x = (best_x as f64 + local_x * cos - local_y * sin)
                            .round()
                            .clamp(0.0, width as f64 - 1.0)
                            as usize;
                        let sample_y = (best_y as f64 + local_x * sin + local_y * cos)
                            .round()
                            .clamp(0.0, height as f64 - 1.0)
                            as usize;
                        observed.push(frames[frame_offset + sample_y * width + sample_x] as f64);
                    }
                }
                for (template, observed) in template_values.iter_mut().zip(observed) {
                    *template = *template * 0.88 + observed * 0.12;
                }
                template_sample_mean =
                    template_values.iter().sum::<f64>() / template_values.len().max(1) as f64;
                template_sample_energy = template_values
                    .iter()
                    .map(|value| {
                        let centered = value - template_sample_mean;
                        centered * centered
                    })
                    .sum::<f64>()
                    .max(0.000_001);
            }
            confidence_total += confidence.clamp(0.0, 1.0);
            confidence_count += 1;
            frame_confidences.push(confidence.clamp(0.0, 1.0));
            if confidence >= 0.35 {
                smooth_rotation = (smooth_rotation * 0.7 + best_rotation * 0.3).clamp(-45.0, 45.0);
                smooth_x = smooth_x * 0.55 + best_x as f64 * 0.45;
                smooth_y = smooth_y * 0.55 + best_y as f64 * 0.45;
                smooth_scale = (smooth_scale * 0.7 + best_scale * 0.3).clamp(0.75, 1.35);
                radius = (radius - 1).max(12);
                velocity_x = smooth_x - previous_x;
                velocity_y = smooth_y - previous_y;
            } else {
                radius = (radius + 6).min(48);
                velocity_x *= 0.7;
                velocity_y *= 0.7;
            }
        }
        let tracked_frame = frame_confidences
            .get(frame_index)
            .copied()
            .unwrap_or_default()
            >= 0.35;
        if (frame_index % 2 == 0 || frame_index + 1 == frame_count)
            && (tracked_frame || frame_index + 1 == frame_count)
        {
            let time = (frame_index as f64 / fps / clip.speed.max(0.000_001)).min(clip.duration);
            let dx = (smooth_x - center_x) * x_scale;
            let dy = (smooth_y - center_y) * y_scale;
            let direction = if invert { -1.0 } else { 1.0 };
            x_points.push(Keyframe {
                time,
                value: base_x + direction * dx,
                easing: Easing::Linear,
                bezier: None,
            });
            y_points.push(Keyframe {
                time,
                value: base_y + direction * dy,
                easing: Easing::Linear,
                bezier: None,
            });
            let scale_factor = if invert {
                1.0 / smooth_scale.max(0.1)
            } else {
                smooth_scale
            };
            scale_x_points.push(Keyframe {
                time,
                value: base_scale * scale_factor,
                easing: Easing::Linear,
                bezier: None,
            });
            scale_y_points.push(Keyframe {
                time,
                value: base_scale * scale_factor,
                easing: Easing::Linear,
                bezier: None,
            });
            rotation_points.push(Keyframe {
                time,
                value: base_rotation + direction * smooth_rotation,
                easing: Easing::Linear,
                bezier: None,
            });
        }
    }
    let average_confidence = if confidence_count == 0 {
        1.0
    } else {
        confidence_total / confidence_count as f64
    };
    Ok((
        vec![
            KeyframeTrack {
                property: "transform.x".into(),
                points: x_points,
            },
            KeyframeTrack {
                property: "transform.y".into(),
                points: y_points,
            },
            KeyframeTrack {
                property: "transform.scale_x".into(),
                points: scale_x_points,
            },
            KeyframeTrack {
                property: "transform.scale_y".into(),
                points: scale_y_points,
            },
            KeyframeTrack {
                property: "transform.rotation_degrees".into(),
                points: rotation_points,
            },
        ],
        average_confidence,
    ))
}

fn remap_polygon_point_keyframes_after_insertion(
    tracks: &[KeyframeTrack],
    inserted_index: usize,
) -> Vec<KeyframeTrack> {
    tracks
        .iter()
        .map(|track| {
            let Some(suffix) = track.property.strip_prefix("mask.point.") else {
                return track.clone();
            };
            let Some((index_text, axis)) = suffix.split_once('.') else {
                return track.clone();
            };
            let Ok(index) = index_text.parse::<usize>() else {
                return track.clone();
            };
            let mut remapped = track.clone();
            if index >= inserted_index {
                remapped.property = format!("mask.point.{}.{}", index + 1, axis);
            }
            remapped
        })
        .collect()
}

fn remap_polygon_point_keyframes_after_removal(
    tracks: &[KeyframeTrack],
    removed_index: usize,
) -> Vec<KeyframeTrack> {
    tracks
        .iter()
        .filter_map(|track| {
            let Some(suffix) = track.property.strip_prefix("mask.point.") else {
                return Some(track.clone());
            };
            let Some((index_text, axis)) = suffix.split_once('.') else {
                return Some(track.clone());
            };
            let Ok(index) = index_text.parse::<usize>() else {
                return Some(track.clone());
            };
            if index == removed_index {
                return None;
            }
            let mut remapped = track.clone();
            if index > removed_index {
                remapped.property = format!("mask.point.{}.{}", index - 1, axis);
            }
            Some(remapped)
        })
        .collect()
}

fn decode_mono_samples(
    path: &str,
    start: f64,
    duration: f64,
    sample_rate: u32,
) -> Result<Vec<i16>, String> {
    let output = ProcessCommand::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            &format!("{start:.6}"),
            "-t",
            &format!("{duration:.6}"),
            "-i",
            path,
            "-vn",
            "-ac",
            "1",
            "-ar",
            &sample_rate.to_string(),
            "-f",
            "s16le",
            "pipe:1",
        ])
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(output
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|bytes| i16::from_le_bytes(*bytes))
        .collect())
}

fn estimate_audio_delay(
    reference_path: &str,
    reference_start: f64,
    target_path: &str,
    target_start: f64,
    duration: f64,
) -> Result<f64, String> {
    let sample_rate = 1000usize;
    let reference = decode_mono_samples(
        reference_path,
        reference_start,
        duration,
        sample_rate as u32,
    )?;
    let target = decode_mono_samples(target_path, target_start, duration, sample_rate as u32)?;
    if reference.len() < sample_rate || target.len() < sample_rate {
        return Err("not enough audio samples for synchronization".into());
    }
    let maximum_lag = (5 * sample_rate)
        .min(reference.len() / 2)
        .min(target.len() / 2);
    let mut best_lag = 0isize;
    let mut best_correlation = 0.0f64;
    for lag in -(maximum_lag as isize)..=(maximum_lag as isize) {
        let (reference_offset, target_offset) = if lag >= 0 {
            (0usize, lag as usize)
        } else {
            ((-lag) as usize, 0usize)
        };
        let length = (reference.len() - reference_offset).min(target.len() - target_offset);
        if length < sample_rate / 2 {
            continue;
        }
        let mut dot = 0.0f64;
        let mut reference_energy = 0.0f64;
        let mut target_energy = 0.0f64;
        for index in 0..length {
            let left = f64::from(reference[reference_offset + index]);
            let right = f64::from(target[target_offset + index]);
            dot += left * right;
            reference_energy += left * left;
            target_energy += right * right;
        }
        let correlation = dot / (reference_energy * target_energy).sqrt().max(1.0);
        if correlation > best_correlation {
            best_correlation = correlation;
            best_lag = lag;
        }
    }
    if best_correlation < 0.12 {
        return Err(format!(
            "audio waveforms do not correlate strongly (best correlation {best_correlation:.2})"
        ));
    }
    Ok(best_lag as f64 / sample_rate as f64)
}

fn slice_constant_speed_keyframes(
    tracks: &[KeyframeTrack],
    source_start: f64,
    source_end: f64,
    speed: f64,
) -> Vec<KeyframeTrack> {
    let speed = speed.max(0.000_001);
    tracks
        .iter()
        .filter_map(|track| {
            let points = track
                .points
                .iter()
                .filter_map(|point| {
                    let source_time = point.time * speed;
                    ((source_start - 0.000_001..=source_end + 0.000_001).contains(&source_time))
                        .then(|| Keyframe {
                            time: ((source_time - source_start) / speed).max(0.0),
                            value: point.value,
                            easing: point.easing,
                            bezier: point.bezier,
                        })
                })
                .collect::<Vec<_>>();
            (!points.is_empty()).then(|| KeyframeTrack {
                property: track.property.clone(),
                points,
            })
        })
        .collect()
}

fn detect_silence_intervals(
    path: &str,
    source_in: f64,
    source_out: f64,
    threshold_db: f64,
    minimum_duration: f64,
) -> Result<Vec<(f64, f64)>, String> {
    let output = ProcessCommand::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "info",
            "-i",
            path,
            "-af",
            &format!(
                "atrim=start={source_in:.6}:end={source_out:.6},asetpts=PTS-STARTPTS,silencedetect=noise={threshold_db:.1}dB:d={minimum_duration:.3}"
            ),
            "-f",
            "null",
            "-",
        ])
        .output()
        .map_err(|error| error.to_string())?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut intervals = Vec::new();
    let mut current_start: Option<f64> = None;
    for line in stderr.lines() {
        if let Some(position) = line.find("silence_start:") {
            let value = line[position + "silence_start:".len()..]
                .split_whitespace()
                .next()
                .and_then(|value| value.parse::<f64>().ok());
            current_start = value;
        } else if let Some(position) = line.find("silence_end:") {
            let value = line[position + "silence_end:".len()..]
                .split_whitespace()
                .next()
                .and_then(|value| value.parse::<f64>().ok());
            if let (Some(start), Some(end)) = (current_start.take(), value) {
                if end > start {
                    intervals.push((start, end));
                }
            }
        }
    }
    if !output.status.success() {
        return Err(stderr.trim().to_owned());
    }
    if let Some(start) = current_start {
        intervals.push((start, source_out - source_in));
    }
    Ok(intervals)
}

fn analyze_white_balance(
    path: &str,
    source_time: f64,
    is_video: bool,
) -> Result<(f64, f64, f64), String> {
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
    ];
    if is_video {
        args.extend(["-ss".to_string(), format!("{source_time:.6}")]);
    }
    args.extend([
        "-i".to_string(),
        path.to_string(),
        "-frames:v".to_string(),
        "1".to_string(),
        "-vf".to_string(),
        "scale=64:64".to_string(),
        "-f".to_string(),
        "rawvideo".to_string(),
        "-pix_fmt".to_string(),
        "rgb24".to_string(),
        "pipe:1".to_string(),
    ]);
    let output = ProcessCommand::new("ffmpeg")
        .args(args)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    if output.stdout.len() != 64 * 64 * 3 {
        return Err("white-balance frame size mismatch".into());
    }
    let mut sums = [0.0f64; 3];
    for pixel in output.stdout.as_chunks::<3>().0 {
        for channel in 0..3 {
            sums[channel] += f64::from(pixel[channel]);
        }
    }
    let count = (64 * 64) as f64;
    let means = [sums[0] / count, sums[1] / count, sums[2] / count];
    let target = (means[0] * 0.299 + means[1] * 0.587 + means[2] * 0.114).max(1.0);
    let gain = |channel: usize| (target / means[channel].max(1.0)).clamp(0.72, 1.38);
    Ok((gain(0), gain(1), gain(2)))
}

fn detect_beat_times(path: &str) -> Result<Vec<f64>, String> {
    let output = ProcessCommand::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            path,
            "-vn",
            "-ac",
            "1",
            "-ar",
            "8000",
            "-f",
            "f32le",
            "pipe:1",
        ])
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    if output.stdout.len() < 4096 {
        return Err("not enough audio samples for beat detection".into());
    }
    let (chunks, _) = output.stdout.as_chunks::<4>();
    let samples = chunks
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect::<Vec<_>>();
    Ok(onset_times_from_samples(&samples, 8000.0))
}

fn onset_times_from_samples(samples: &[f32], sample_rate: f64) -> Vec<f64> {
    const WINDOW: usize = 1024;
    const HOP: usize = 512;
    let frame_count = samples.len().saturating_sub(WINDOW) / HOP;
    if frame_count < 8 {
        return Vec::new();
    }
    let mut energies = Vec::with_capacity(frame_count);
    for frame in 0..frame_count {
        let start = frame * HOP;
        let energy = samples[start..start + WINDOW]
            .iter()
            .map(|sample| f64::from(sample * sample))
            .sum::<f64>()
            / WINDOW as f64;
        energies.push(energy);
    }
    let mut flux = vec![0.0; frame_count];
    for index in 1..frame_count {
        flux[index] = (energies[index] - energies[index - 1]).max(0.0);
    }
    let mean = flux.iter().sum::<f64>() / frame_count as f64;
    let variance = flux
        .iter()
        .map(|value| {
            let delta = value - mean;
            delta * delta
        })
        .sum::<f64>()
        / frame_count as f64;
    let threshold = mean + variance.sqrt() * 1.15;
    let min_spacing_frames = (0.22 * sample_rate / HOP as f64).ceil() as usize;
    let mut peaks = Vec::new();
    let mut last_peak = 0usize;
    for index in 2..frame_count.saturating_sub(2) {
        let value = flux[index];
        if value < threshold
            || value <= flux[index - 1]
            || value < flux[index + 1]
            || (!peaks.is_empty() && index - last_peak < min_spacing_frames)
        {
            continue;
        }
        peaks.push((index as f64 * HOP as f64 + WINDOW as f64 * 0.5) / sample_rate);
        last_peak = index;
    }
    peaks
}

fn extract_waveform_cached(path: &str, buckets: usize) -> Result<Vec<f64>, String> {
    let cache_dir = cache_directory("waveforms");
    std::fs::create_dir_all(&cache_dir).map_err(|error| error.to_string())?;
    let mut key = format!("{path}:{buckets}");
    if let Ok(metadata) = std::fs::metadata(path) {
        key.push_str(&format!(":{}", metadata.len()));
        if let Ok(modified) = metadata.modified()
            && let Ok(duration) = modified.duration_since(std::time::UNIX_EPOCH)
        {
            key.push_str(&format!(":{}", duration.as_nanos()));
        }
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    let cache_path = cache_dir.join(format!("{:016x}.json", hasher.finish()));
    if cache_path.exists() {
        let bytes = std::fs::read(&cache_path).map_err(|error| error.to_string())?;
        return serde_json::from_slice(&bytes).map_err(|error| error.to_string());
    }
    let peaks = extract_waveform(path, buckets).map_err(|error| error.to_string())?;
    if let Ok(bytes) = serde_json::to_vec(&peaks) {
        let _ = std::fs::write(&cache_path, bytes);
    }
    Ok(peaks)
}

fn extract_thumbnail_cached(path: &str, time: f64) -> Result<ColorImage, String> {
    let cache_dir = cache_directory("thumbnails");
    std::fs::create_dir_all(&cache_dir).map_err(|error| error.to_string())?;
    let mut key = format!("{path}:{time:.3}");
    if let Ok(metadata) = std::fs::metadata(path) {
        key.push_str(&format!(":{}", metadata.len()));
        if let Ok(modified) = metadata.modified()
            && let Ok(duration) = modified.duration_since(std::time::UNIX_EPOCH)
        {
            key.push_str(&format!(":{}", duration.as_nanos()));
        }
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    let cache_path = cache_dir.join(format!("{:016x}.ppm", hasher.finish()));
    let bytes = if cache_path.exists() {
        std::fs::read(&cache_path).map_err(|error| error.to_string())?
    } else {
        let output = ProcessCommand::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                &format!("{time:.3}"),
                "-i",
                path,
                "-frames:v",
                "1",
                "-vf",
                "scale=160:-2",
                "-f",
                "image2pipe",
                "-vcodec",
                "ppm",
                "-",
            ])
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        let _ = std::fs::write(&cache_path, &output.stdout);
        output.stdout
    };
    parse_ppm(&bytes).ok_or_else(|| "invalid thumbnail image".into())
}

fn accumulated_drag(
    ui: &egui::Ui,
    response: &egui::Response,
    key: &str,
    clip_id: &str,
) -> (f32, f32, f32, f32) {
    let drag_state_id = ui.id().with((key, clip_id));
    if response.drag_started() {
        if let Some(position) = response.interact_pointer_pos() {
            ui.ctx()
                .data_mut(|data| data.insert_temp(drag_state_id, position));
        }
    }
    let drag_origin = ui.ctx().data(|data| data.get_temp::<Pos2>(drag_state_id));
    let pointer_position = ui.ctx().input(|input| {
        input
            .pointer
            .interact_pos()
            .or_else(|| input.pointer.latest_pos())
    });
    let total_drag_delta = drag_origin
        .zip(pointer_position)
        .map(|(origin, position)| position - origin)
        .unwrap_or(Vec2::ZERO);
    let active_delta = if response.dragged() {
        total_drag_delta
    } else {
        Vec2::ZERO
    };
    (
        active_delta.x,
        total_drag_delta.x,
        active_delta.y,
        total_drag_delta.y,
    )
}

fn template_text_clip(
    id: &str,
    name: &str,
    content: &str,
    start: f64,
    duration: f64,
    y: f64,
    style: TextStyle,
) -> Clip {
    Clip {
        id: id.into(),
        name: name.into(),
        enabled: true,
        color: None,
        asset: AssetRef {
            path: String::new(),
            proxy_path: None,
            media_type: AssetType::Text,
        },
        text_content: Some(content.into()),
        text_style: Some(style),
        timeline_start: start,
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
        transform: Transform {
            y,
            ..Transform::default()
        },
        opacity: 1.0,
        volume: 0.0,
        pan: 0.0,
        effects: Vec::new(),
        keyframes: Vec::new(),
        group_id: None,
    }
}

fn keyframe_track(property: &str, points: Vec<(f64, f64)>) -> KeyframeTrack {
    KeyframeTrack {
        property: property.into(),
        points: points
            .into_iter()
            .map(|(time, value)| Keyframe {
                time,
                value,
                easing: Easing::EaseInOut,
                bezier: None,
            })
            .collect(),
    }
}

fn replace_keyframe_tracks(existing: &mut Vec<KeyframeTrack>, tracks: Vec<KeyframeTrack>) {
    for track in tracks {
        existing.retain(|candidate| candidate.property != track.property);
        existing.push(track);
    }
}

fn push_effect_once(effects: &mut Vec<Effect>, mut effect: Effect) {
    if !effects
        .iter()
        .any(|candidate| candidate.kind == effect.kind)
    {
        effect.id = unique_id("preset-effect");
        effects.push(effect);
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct EffectTemplate {
    effects: Vec<Effect>,
    keyframes: Vec<KeyframeTrack>,
}

fn sanitize_template_name(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

fn effect_template_directory() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".rustcut")
        .join("effect-templates")
}

fn apply_clip_preset(
    preset: &str,
    clip: &Clip,
    effects: &mut Vec<Effect>,
    keyframes: &mut Vec<KeyframeTrack>,
) {
    let duration = clip.duration.max(0.2);
    match preset {
        "shake" => {
            let mut x_points = vec![(0.0, clip.transform.x)];
            let mut y_points = vec![(0.0, clip.transform.y)];
            let steps = 12;
            for index in 1..=steps {
                let time = duration * index as f64 / steps as f64;
                let decay = 1.0 - index as f64 / (steps as f64 + 1.0);
                let phase = index as f64 * 2.399_963;
                x_points.push((time, clip.transform.x + phase.sin() * 12.0 * decay));
                y_points.push((time, clip.transform.y + phase.cos() * 8.0 * decay));
            }
            replace_keyframe_tracks(
                keyframes,
                vec![
                    keyframe_track("transform.x", x_points),
                    keyframe_track("transform.y", y_points),
                ],
            );
        }
        "punch" => {
            replace_keyframe_tracks(
                keyframes,
                vec![
                    keyframe_track(
                        "transform.scale_x",
                        vec![
                            (0.0, clip.transform.scale_x),
                            (duration * 0.12, clip.transform.scale_x * 1.22),
                            (duration * 0.28, clip.transform.scale_x * 0.96),
                            (duration * 0.45, clip.transform.scale_x),
                        ],
                    ),
                    keyframe_track(
                        "transform.scale_y",
                        vec![
                            (0.0, clip.transform.scale_y),
                            (duration * 0.12, clip.transform.scale_y * 1.22),
                            (duration * 0.28, clip.transform.scale_y * 0.96),
                            (duration * 0.45, clip.transform.scale_y),
                        ],
                    ),
                ],
            );
        }
        "spin" => {
            replace_keyframe_tracks(
                keyframes,
                vec![keyframe_track(
                    "transform.rotation_degrees",
                    vec![
                        (0.0, clip.transform.rotation_degrees),
                        (duration, clip.transform.rotation_degrees + 360.0),
                    ],
                )],
            );
        }
        "flash" => {
            replace_keyframe_tracks(
                keyframes,
                vec![keyframe_track(
                    "opacity",
                    vec![
                        (0.0, clip.opacity),
                        (duration * 0.12, clip.opacity * 0.35),
                        (duration * 0.24, clip.opacity),
                        (duration * 0.42, clip.opacity * 0.45),
                        (duration * 0.56, clip.opacity),
                    ],
                )],
            );
        }
        "vintage" => {
            push_effect_once(effects, make_effect(EffectKind::Sepia));
            push_effect_once(effects, make_effect(EffectKind::Vignette));
            let mut noise = make_effect(EffectKind::Noise);
            noise.params = json!({"strength": 8.0});
            push_effect_once(effects, noise);
        }
        "noir" => {
            push_effect_once(effects, make_effect(EffectKind::Grayscale));
            let mut contrast = make_effect(EffectKind::Contrast);
            contrast.params = json!({"amount": 1.28});
            push_effect_once(effects, contrast);
        }
        "dream" => {
            let mut brightness = make_effect(EffectKind::Brightness);
            brightness.params = json!({"amount": 0.04});
            push_effect_once(effects, brightness);
            let mut blur = make_effect(EffectKind::Blur);
            blur.params = json!({"sigma": 1.4});
            push_effect_once(effects, blur);
            let mut saturation = make_effect(EffectKind::Saturation);
            saturation.params = json!({"amount": 1.18});
            push_effect_once(effects, saturation);
        }
        _ => {}
    }
}

fn load_preview_frame(project: &Project, playhead: f64, preview_scale: f64) -> Option<ColorImage> {
    let config = ExportConfig {
        preview_scale,
        ..ExportConfig::default()
    };
    render_preview_ppm(project, playhead, &config)
        .ok()
        .and_then(|ppm| parse_ppm(&ppm))
        .or_else(|| load_source_preview(project, playhead))
}

fn load_source_preview(project: &Project, playhead: f64) -> Option<ColorImage> {
    let track = project.primary_video_track()?;
    let clip = track
        .clips
        .iter()
        .find(|clip| clip.timeline_start <= playhead && playhead < clip.end())?;
    let elapsed = (playhead - clip.timeline_start) * clip.speed;
    let source_time = if clip.reverse {
        clip.source_out() - elapsed
    } else {
        clip.source_in + elapsed
    };
    let input_path = clip
        .asset
        .proxy_path
        .as_deref()
        .filter(|path| PathBuf::from(path).exists())
        .unwrap_or(&clip.asset.path);
    let output = ProcessCommand::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            &format!("{source_time:.6}"),
            "-i",
            input_path,
            "-frames:v",
            "1",
            "-f",
            "image2pipe",
            "-vcodec",
            "ppm",
            "pipe:1",
        ])
        .output()
        .ok()?;
    output
        .status
        .success()
        .then_some(())
        .and(parse_ppm(&output.stdout))
}

fn parse_ppm(bytes: &[u8]) -> Option<ColorImage> {
    let mut parts = bytes.splitn(4, |byte| byte.is_ascii_whitespace());
    if parts.next()? != b"P6" {
        return None;
    }
    let width = std::str::from_utf8(parts.next()?)
        .ok()?
        .parse::<usize>()
        .ok()?;
    let height = std::str::from_utf8(parts.next()?)
        .ok()?
        .parse::<usize>()
        .ok()?;
    let rest = parts.next()?;
    if rest.len() < 4 || !rest.starts_with(b"255") {
        return None;
    }
    let pixels = &rest[4..];
    if pixels.len() < width * height * 3 {
        return None;
    }
    Some(ColorImage::from_rgb(
        [width, height],
        &pixels[..width * height * 3],
    ))
}

fn track_planar_motion(
    clip: &Clip,
    frame_rate: f64,
    center: Option<(f64, f64)>,
    planar_size: (f64, f64),
) -> Result<(Vec<KeyframeTrack>, f64), String> {
    let info = probe_media(&clip.asset.path).map_err(|error| error.to_string())?;
    let source_width = info.width.ok_or("video width unavailable")?;
    let source_height = info.height.ok_or("video height unavailable")?;
    let analysis_width = source_width.clamp(64, 320) & !1;
    let analysis_height = ((source_height as f64 * analysis_width as f64
        / source_width.max(1) as f64)
        .round() as u32)
        .max(64)
        & !1;
    let fps = frame_rate.clamp(4.0, 12.0);
    let duration = clip.source_duration().clamp(0.2, 20.0);
    let output = ProcessCommand::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            &format!("{:.6}", clip.source_in),
            "-t",
            &format!("{duration:.6}"),
            "-i",
            &clip.asset.path,
            "-vf",
            &format!(
                "{}scale={analysis_width}:-2,fps={fps:.3},format=gray",
                if clip.reverse { "reverse," } else { "" }
            ),
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let width = analysis_width as usize;
    let height = analysis_height as usize;
    let frame_size = width * height;
    let frame_count = output.stdout.len() / frame_size;
    if frame_count < 2 {
        return Err("not enough frames decoded for planar tracking".into());
    }
    let frames = &output.stdout[..frame_count * frame_size];
    let center_x = center.map(|(x, _)| x).unwrap_or(0.5).clamp(0.2, 0.8);
    let center_y = center.map(|(_, y)| y).unwrap_or(0.5).clamp(0.2, 0.8);
    let quad_width = planar_size
        .0
        .clamp(0.08, 0.9)
        .min(center_x * 1.6)
        .min((1.0 - center_x) * 1.6);
    let quad_height = planar_size
        .1
        .clamp(0.08, 0.9)
        .min(center_y * 1.6)
        .min((1.0 - center_y) * 1.6);
    if quad_width < 0.08 || quad_height < 0.08 {
        return Err("planar tracking reference is too close to the frame edge".into());
    }
    let initial = [
        (
            "x0",
            "y0",
            center_x - quad_width / 2.0,
            center_y - quad_height / 2.0,
        ),
        (
            "x1",
            "y1",
            center_x + quad_width / 2.0,
            center_y - quad_height / 2.0,
        ),
        (
            "x2",
            "y2",
            center_x - quad_width / 2.0,
            center_y + quad_height / 2.0,
        ),
        (
            "x3",
            "y3",
            center_x + quad_width / 2.0,
            center_y + quad_height / 2.0,
        ),
    ];
    let template_size = 16usize.min(width / 8).min(height / 8).max(8);
    let step = 2usize;
    let sample_count = (template_size / step).max(1);
    let mut corner_tracks = Vec::new();
    let mut confidence_total = 0.0;
    let mut confidence_count = 0usize;

    for &(x_key, y_key, normalized_x, normalized_y) in &initial {
        let start_x = (normalized_x * width as f64).round() as isize;
        let start_y = (normalized_y * height as f64).round() as isize;
        let origin_x = (start_x - template_size as isize / 2)
            .clamp(0, width as isize - template_size as isize) as usize;
        let origin_y = (start_y - template_size as isize / 2)
            .clamp(0, height as isize - template_size as isize) as usize;
        let mut template = Vec::with_capacity(sample_count * sample_count);
        for ty in (0..template_size).step_by(step) {
            for tx in (0..template_size).step_by(step) {
                template.push(frames[(origin_y + ty) * width + origin_x + tx] as f64);
            }
        }
        let template_mean = template.iter().sum::<f64>() / template.len().max(1) as f64;
        let template_energy = template
            .iter()
            .map(|value| {
                let centered = value - template_mean;
                centered * centered
            })
            .sum::<f64>()
            .max(0.000_001);
        if template_energy / (template.len().max(1) as f64) < 8.0 {
            return Err("planar tracking corner has too little texture".into());
        }
        let mut current_x = start_x as f64;
        let mut current_y = start_y as f64;
        let mut velocity_x = 0.0;
        let mut velocity_y = 0.0;
        let mut radius = 10isize;
        let mut x_points = vec![Keyframe {
            time: 0.0,
            value: normalized_x,
            easing: Easing::Linear,
            bezier: None,
        }];
        let mut y_points = vec![Keyframe {
            time: 0.0,
            value: normalized_y,
            easing: Easing::Linear,
            bezier: None,
        }];
        let mut live_template = template;
        let mut live_mean = template_mean;
        let mut live_energy = template_energy;
        for frame_index in 1..frame_count {
            let frame_offset = frame_index * frame_size;
            let guess_x = (current_x + velocity_x).round() as isize;
            let guess_y = (current_y + velocity_y).round() as isize;
            let mut best_x = guess_x;
            let mut best_y = guess_y;
            let mut best_correlation = -1.0f64;
            for candidate_y in (guess_y - radius)..=(guess_y + radius) {
                for candidate_x in (guess_x - radius)..=(guess_x + radius) {
                    let ox = candidate_x - template_size as isize / 2;
                    let oy = candidate_y - template_size as isize / 2;
                    if ox < 0
                        || oy < 0
                        || ox + template_size as isize > width as isize
                        || oy + template_size as isize > height as isize
                    {
                        continue;
                    }
                    let mut samples = Vec::with_capacity(sample_count * sample_count);
                    for ty in (0..template_size).step_by(step) {
                        for tx in (0..template_size).step_by(step) {
                            samples.push(
                                frames[frame_offset + (oy as usize + ty) * width + ox as usize + tx]
                                    as f64,
                            );
                        }
                    }
                    let sample_mean = samples.iter().sum::<f64>() / samples.len().max(1) as f64;
                    let mut dot = 0.0;
                    let mut sample_energy = 0.0;
                    for (template_value, sample) in live_template.iter().zip(samples.iter()) {
                        let template_centered = template_value - live_mean;
                        let sample_centered = sample - sample_mean;
                        dot += template_centered * sample_centered;
                        sample_energy += sample_centered * sample_centered;
                    }
                    let correlation = dot / (live_energy * sample_energy.max(0.000_001)).sqrt();
                    if correlation > best_correlation {
                        best_correlation = correlation;
                        best_x = candidate_x;
                        best_y = candidate_y;
                    }
                }
            }
            confidence_total += best_correlation.max(0.0);
            confidence_count += 1;
            let previous_x = current_x;
            let previous_y = current_y;
            if best_correlation >= 0.35 {
                current_x = current_x * 0.35 + best_x as f64 * 0.65;
                current_y = current_y * 0.35 + best_y as f64 * 0.65;
                velocity_x = velocity_x * 0.55 + (current_x - previous_x) * 0.45;
                velocity_y = velocity_y * 0.55 + (current_y - previous_y) * 0.45;
                radius = (radius - 1).max(8);
            } else {
                current_x += velocity_x;
                current_y += velocity_y;
                velocity_x *= 0.8;
                velocity_y *= 0.8;
                radius = (radius + 6).min(32);
            }
            if best_correlation >= 0.65 {
                let ox = (best_x - template_size as isize / 2).max(0) as usize;
                let oy = (best_y - template_size as isize / 2).max(0) as usize;
                let mut index = 0usize;
                for ty in (0..template_size).step_by(step) {
                    for tx in (0..template_size).step_by(step) {
                        let observed = frames[frame_offset
                            + (oy + ty).min(height - 1) * width
                            + (ox + tx).min(width - 1)]
                            as f64;
                        live_template[index] = live_template[index] * 0.9 + observed * 0.1;
                        index += 1;
                    }
                }
                live_mean = live_template.iter().sum::<f64>() / live_template.len().max(1) as f64;
                live_energy = live_template
                    .iter()
                    .map(|value| {
                        let centered = value - live_mean;
                        centered * centered
                    })
                    .sum::<f64>()
                    .max(0.000_001);
            }
            if best_correlation >= 0.18 {
                let time =
                    (frame_index as f64 / fps / clip.speed.max(0.000_001)).min(clip.duration);
                x_points.push(Keyframe {
                    time,
                    value: (current_x / width as f64).clamp(0.0, 1.0),
                    easing: Easing::Linear,
                    bezier: None,
                });
                y_points.push(Keyframe {
                    time,
                    value: (current_y / height as f64).clamp(0.0, 1.0),
                    easing: Easing::Linear,
                    bezier: None,
                });
            }
        }
        corner_tracks.push(KeyframeTrack {
            property: format!("effect.corner_pin.{x_key}"),
            points: x_points,
        });
        corner_tracks.push(KeyframeTrack {
            property: format!("effect.corner_pin.{y_key}"),
            points: y_points,
        });
    }
    let confidence = confidence_total / confidence_count.max(1) as f64;
    if confidence < 0.12 {
        return Err(format!(
            "planar tracking confidence is too low ({confidence:.2})"
        ));
    }
    Ok((corner_tracks, confidence))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_tracker_generates_transform_keyframes() {
        let directory =
            std::env::temp_dir().join(format!("rustcut-track-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let video = directory.join("moving.mp4");
        let status = ProcessCommand::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=12:duration=2",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&video)
            .status()
            .unwrap();
        assert!(status.success());
        let clip = Clip {
            id: "track".into(),
            name: "track".into(),
            enabled: true,
            color: None,
            asset: AssetRef {
                path: video.to_string_lossy().into_owned(),
                proxy_path: None,
                media_type: AssetType::Video,
            },
            text_content: None,
            text_style: None,
            timeline_start: 0.0,
            duration: 2.0,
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
        };
        let (tracks, confidence) =
            track_center_motion(&clip, 12.0, 320, 180, None, 0.0, 0.0, 1.0, 0.0, true).unwrap();
        assert_eq!(tracks.len(), 5);
        assert!(tracks[0].points.len() >= 8);
        assert!(tracks[1].points.len() >= 8);
        assert!((0.0..=1.0).contains(&confidence));
        let (planar_tracks, planar_confidence) =
            track_planar_motion(&clip, 12.0, None, (0.36, 0.36)).unwrap();
        assert_eq!(planar_tracks.len(), 8);
        assert!(planar_tracks.iter().all(|track| track.points.len() >= 8));
        assert!(planar_confidence > 0.12);
    }

    #[test]
    fn face_tracker_generates_transform_keyframes() {
        let directory =
            std::env::temp_dir().join(format!("rustcut-face-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let video = directory.join("face.mp4");
        let image = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/test-face.jpg");
        let status = ProcessCommand::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-loop",
                "1",
                "-framerate",
                "8",
                "-t",
                "1.5",
                "-i",
                image,
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&video)
            .status()
            .unwrap();
        assert!(status.success());
        let clip = Clip {
            id: "face".into(),
            name: "face".into(),
            enabled: true,
            color: None,
            asset: AssetRef {
                path: video.to_string_lossy().into_owned(),
                proxy_path: None,
                media_type: AssetType::Video,
            },
            text_content: None,
            text_style: None,
            timeline_start: 0.0,
            duration: 1.5,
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
        };
        let (tracks, confidence) =
            track_face_motion(&clip, 8.0, 640, 360, 0.0, 0.0, 1.0, 0.0, false).unwrap();
        assert_eq!(tracks.len(), 5);
        assert!(tracks[0].points.len() >= 4);
        assert!(confidence > 0.25, "confidence {confidence}");
    }

    #[test]
    fn polygon_point_removal_remaps_indexed_keyframes() {
        let tracks = vec![
            KeyframeTrack {
                property: "mask.point.0.x".into(),
                points: vec![],
            },
            KeyframeTrack {
                property: "mask.point.1.y".into(),
                points: vec![],
            },
            KeyframeTrack {
                property: "mask.point.2.x".into(),
                points: vec![],
            },
            KeyframeTrack {
                property: "x".into(),
                points: vec![],
            },
        ];
        let remapped = remap_polygon_point_keyframes_after_removal(&tracks, 1);
        let properties = remapped
            .iter()
            .map(|track| track.property.as_str())
            .collect::<Vec<_>>();
        assert_eq!(properties, ["mask.point.0.x", "mask.point.1.x", "x"]);
    }

    #[test]
    fn audio_sync_estimates_positive_target_delay() {
        let unique = std::process::id();
        let reference = std::env::temp_dir().join(format!("rustcut-sync-ref-{unique}.wav"));
        let target = std::env::temp_dir().join(format!("rustcut-sync-target-{unique}.wav"));
        let reference_status = ProcessCommand::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "anoisesrc=duration=3:seed=42:amplitude=0.8",
            ])
            .arg(&reference)
            .status()
            .unwrap();
        assert!(reference_status.success());
        let target_status = ProcessCommand::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "anoisesrc=duration=2:seed=42:amplitude=0.8,adelay=1000",
            ])
            .arg(&target)
            .status()
            .unwrap();
        assert!(target_status.success());
        let delay = estimate_audio_delay(
            &reference.to_string_lossy(),
            0.0,
            &target.to_string_lossy(),
            0.0,
            3.0,
        )
        .unwrap();
        assert!((delay - 1.0).abs() < 0.03, "delay {delay}");
        let _ = std::fs::remove_file(reference);
        let _ = std::fs::remove_file(target);
    }

    #[test]
    fn silence_detection_finds_quiet_middle() {
        let media =
            std::env::temp_dir().join(format!("rustcut-silence-{}.wav", std::process::id()));
        let status = ProcessCommand::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=3,volume='if(between(t,1,2),0,1)':eval=frame",
            ])
            .arg(&media)
            .status()
            .unwrap();
        assert!(status.success());
        let intervals =
            detect_silence_intervals(&media.to_string_lossy(), 0.0, 3.0, -35.0, 0.45).unwrap();
        assert_eq!(intervals.len(), 1, "{intervals:?}");
        assert!((intervals[0].0 - 1.0).abs() < 0.2, "{intervals:?}");
        assert!((intervals[0].1 - 2.0).abs() < 0.25, "{intervals:?}");
        let _ = std::fs::remove_file(media);
    }

    #[test]
    fn white_balance_analysis_corrects_color_cast() {
        let media =
            std::env::temp_dir().join(format!("rustcut-white-balance-{}.png", std::process::id()));
        let status = ProcessCommand::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=64x64",
                "-frames:v",
                "1",
            ])
            .arg(&media)
            .status()
            .unwrap();
        assert!(status.success());
        let (red, green, blue) =
            analyze_white_balance(&media.to_string_lossy(), 0.0, false).unwrap();
        assert!(red < 1.0, "red gain {red}");
        assert!(green > 1.0, "green gain {green}");
        assert!(blue > 1.0, "blue gain {blue}");
        let _ = std::fs::remove_file(media);
    }

    #[test]
    fn onset_detector_finds_repeated_impulse_peaks() {
        let sample_rate = 8000.0;
        let mut samples = vec![0.0f32; sample_rate as usize * 3];
        for beat in 0..6 {
            let center = ((0.25 + beat as f64 * 0.45) * sample_rate) as usize;
            for offset in 0..24 {
                if center + offset < samples.len() {
                    samples[center + offset] = if offset % 2 == 0 { 0.8 } else { -0.8 };
                }
            }
        }
        let times = onset_times_from_samples(&samples, sample_rate);
        assert!(times.len() >= 4, "times: {times:?}");
        assert!(times.iter().any(|time| (*time - 0.25).abs() < 0.08));
    }
}
