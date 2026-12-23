//! rustcut-studio — gpui-kit native UI for the rustcut editor core.
//!
//! The egui UI (src/bin/rustcut_ui.rs) stays available while this one grows;
//! both sit on the same UI-agnostic core: model, commands, render.

#![allow(clippy::field_reassign_with_default)]
#![allow(clippy::too_many_arguments)]

extern crate gpui_kit as gpui;

use gpui::component::button::{Button, ButtonRounded, ButtonVariants};
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::component::slider::{Slider, SliderEvent, SliderState};
use gpui::component::theme::{Theme, ThemeMode};
use gpui::assets::IconName as KitIconName;
use gpui::component::{ActiveTheme, Disableable, IconName, Sizable};
use gpui::base::{ElementExt, h_flex, v_flex};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use rustcut::commands::{Command, CommandEngine};
use rustcut::model::{AssetType, Project};
use rustcut::render::ExportConfig;
use rustcut::render::ffmpeg::{render_preview_ppm, start_primary_preview_stream, PreviewStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const TRACK_HEADER_WIDTH: f32 = 190.0;
const MEDIA_BIN_WIDTH: f32 = 230.0;

struct StudioAssets;

impl gpui::AssetSource for StudioAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if matches!(path, "cut-logo.png" | "/cut-logo.png" | "assets/cut-logo.png") {
            return Ok(Some(std::borrow::Cow::Borrowed(
                include_bytes!("../../../assets/cut-logo.png") as &[u8],
            )));
        }
        gpui::assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<gpui::SharedString>> {
        let mut paths = gpui::assets::AllAssets.list(path)?;
        paths.push("cut-logo.png".into());
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

actions!(studio, [McCut1, McCut2, McCut3, McCut4, McCut5, McCut6, McCut7, McCut8, McCut9, TogglePlay, StepBack, StepForward, UndoEdit, RedoEdit, DeleteClip, ZoomIn, ZoomOut, SplitAtPlayhead, SaveProject, CopyClip, PasteClip, RippleDelete, OpenProject, AddMarkerAtPlayhead, DuplicateClip, NudgeLeft, NudgeRight, SlipLeft, SlipRight, ToggleLoop, ToggleCompare, NextMarker, PrevMarker, JumpStart, JumpEnd, SelectAllClips, ZoomFit, EscapeBack,
    SetExportIn,
    SetExportOut,
    ClearExportRange,
    ShuttleReverse,
    ShuttlePause,
    ShuttleForward,
    RippleTrimStart,
    RippleTrimEnd,
    PrevEditPoint,
    NextEditPoint,
    ToggleSnapping,
    ShowKeyboardHelp,
]);

fn main() {
    gpui::application()
        .with_assets(StudioAssets)
        .run(move |cx| {
            gpui::init(cx);
            ensure_studio_bounds_store(cx);
            let project_path = std::env::args().nth(1).map(PathBuf::from);
            let bounds = Bounds::centered(None, size(px(1500.0), px(950.0)), cx);
            let mut options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..WindowOptions::default()
            };
            if let Some(titlebar) = options.titlebar.as_mut() {
                titlebar.title = Some("Cut".into());
            }
            cx.bind_keys(vec![
                KeyBinding::new("space", TogglePlay, None),
                KeyBinding::new("left", StepBack, None),
                KeyBinding::new("right", StepForward, None),
                KeyBinding::new("ctrl-z", UndoEdit, None),
                KeyBinding::new("ctrl-shift-z", RedoEdit, None),
                KeyBinding::new("backspace", DeleteClip, None),
                KeyBinding::new("ctrl--", ZoomOut, None),
                KeyBinding::new("ctrl-=", ZoomIn, None),
                KeyBinding::new("ctrl-0", ZoomFit, None),
                KeyBinding::new("s", SplitAtPlayhead, None),
                KeyBinding::new("ctrl-s", SaveProject, None),
                KeyBinding::new("ctrl-o", OpenProject, None),
                KeyBinding::new("m", AddMarkerAtPlayhead, None),
                KeyBinding::new("i", SetExportIn, None),
                KeyBinding::new("o", SetExportOut, None),
                KeyBinding::new("shift-x", ClearExportRange, None),
                KeyBinding::new("j", ShuttleReverse, None),
                KeyBinding::new("k", ShuttlePause, None),
                KeyBinding::new("l", ShuttleForward, None),
                KeyBinding::new("ctrl-c", CopyClip, None),
                KeyBinding::new("ctrl-v", PasteClip, None),
                KeyBinding::new("shift-backspace", RippleDelete, None),
                KeyBinding::new("ctrl-d", DuplicateClip, None),
                KeyBinding::new("ctrl-left", NudgeLeft, None),
                KeyBinding::new("alt-left", SlipLeft, None),
                KeyBinding::new("alt-right", SlipRight, None),
                KeyBinding::new("ctrl-l", ToggleLoop, None),
                KeyBinding::new("ctrl-b", ToggleCompare, None),
                KeyBinding::new("ctrl-right", NudgeRight, None),
                KeyBinding::new("ctrl-m", NextMarker, None),
                KeyBinding::new("ctrl-shift-m", PrevMarker, None),
                KeyBinding::new("home", JumpStart, None),
                KeyBinding::new("end", JumpEnd, None),
                KeyBinding::new("delete", DeleteClip, None),
                KeyBinding::new("q", RippleTrimStart, None),
                KeyBinding::new("w", RippleTrimEnd, None),
                KeyBinding::new("up", PrevEditPoint, None),
                KeyBinding::new("down", NextEditPoint, None),
                KeyBinding::new("n", ToggleSnapping, None),
                KeyBinding::new("-", ZoomOut, None),
                KeyBinding::new("=", ZoomIn, None),
                KeyBinding::new("?", ShowKeyboardHelp, None),
                KeyBinding::new("ctrl-a", SelectAllClips, None),
                KeyBinding::new("1", McCut1, None),
                KeyBinding::new("2", McCut2, None),
                KeyBinding::new("3", McCut3, None),
                KeyBinding::new("4", McCut4, None),
                KeyBinding::new("5", McCut5, None),
                KeyBinding::new("6", McCut6, None),
                KeyBinding::new("7", McCut7, None),
                KeyBinding::new("8", McCut8, None),
                KeyBinding::new("9", McCut9, None),
                KeyBinding::new("escape", EscapeBack, None),
            ]);
            gpui::open_window(options, cx, move |window, cx| {
                Theme::change(ThemeMode::Dark, Some(window), cx);
                apply_studio_theme(cx);
                cx.new(|cx| Studio::new(project_path.clone(), window, cx))
            })
            .detach_and_log_err(cx);
        });
}


/// Studio design system: a Spotifast/GPUI Kit-inspired dark slate shell with
/// soft layered surfaces, generous rounding, readable muted text, and one
/// confident mint accent. The picture still stays dominant, but chrome now has
/// enough separation and contrast to read as a finished desktop product.
fn apply_studio_theme(cx: &mut gpui::App) {
    fn gray(l: f32) -> gpui::Hsla {
        hsla(0.58, 0.14, l, 1.0)
    }
    fn phosphor(l: f32) -> gpui::Hsla {
        hsla(0.39, 0.72, l, 1.0)
    }
    Theme::update(cx, |theme| {
        // surfaces — true black first, then a narrow charcoal ramp
        theme.colors.background = gray(0.042);
        theme.colors.sidebar = gray(0.065);
        theme.colors.secondary = gray(0.100);
        theme.colors.secondary_hover = gray(0.145);
        theme.colors.secondary_active = gray(0.190);
        theme.colors.secondary_foreground = gray(0.90);
        theme.colors.popover = gray(0.075);
        theme.colors.popover_foreground = gray(0.91);
        theme.colors.title_bar = gray(0.055);
        theme.colors.title_bar_border = gray(0.17);
        theme.colors.status_bar = gray(0.055);
        theme.colors.status_bar_border = gray(0.17);
        theme.colors.tab_bar = gray(0.065);
        theme.colors.tab_bar_segmented = gray(0.085);
        theme.colors.tab = gray(0.095);
        theme.colors.tab_active = gray(0.165);
        theme.colors.tab_foreground = gray(0.62);
        theme.colors.tab_active_foreground = gray(0.94);
        theme.colors.list = gray(0.055);
        theme.colors.list_even = gray(0.075);
        theme.colors.list_head = gray(0.100);
        theme.colors.list_hover = gray(0.140);
        theme.colors.list_active = hsla(0.39, 0.48, 0.19, 1.0);
        theme.colors.list_active_border = phosphor(0.36);
        theme.colors.list_highlight_foreground = gray(0.95);
        theme.colors.table = gray(0.055);
        theme.colors.table_even = gray(0.075);
        theme.colors.table_head = gray(0.100);
        theme.colors.table_head_foreground = gray(0.84);
        theme.colors.table_foot = gray(0.100);
        theme.colors.table_foot_foreground = gray(0.84);
        theme.colors.table_hover = gray(0.140);
        theme.colors.table_active = hsla(0.39, 0.48, 0.19, 1.0);
        theme.colors.table_active_border = phosphor(0.36);
        theme.colors.table_row_border = gray(0.16);
        theme.colors.group_box = gray(0.080);
        theme.colors.group_box_foreground = gray(0.90);
        theme.colors.accordion = gray(0.080);
        theme.colors.input = gray(0.105);
        theme.colors.overlay = hsla(0.0, 0.0, 0.0, 0.72);
        theme.colors.window_border = gray(0.17);
        theme.colors.muted = gray(0.105);
        theme.colors.skeleton = gray(0.14);
        // lines
        theme.colors.border = gray(0.17);
        theme.colors.drag_border = phosphor(0.44);
        theme.colors.drop_target = hsla(0.39, 0.50, 0.22, 1.0);
        // text
        theme.colors.foreground = gray(0.91);
        theme.colors.muted_foreground = gray(0.58);
        theme.colors.description_list_label = gray(0.08);
        theme.colors.description_list_label_foreground = gray(0.58);
        theme.colors.caret = phosphor(0.58);
        // phosphor accent, never a white slab
        theme.colors.accent = hsla(0.39, 0.64, 0.36, 1.0);
        theme.colors.accent_foreground = gray(0.94);
        theme.colors.primary = hsla(0.39, 0.72, 0.43, 1.0);
        theme.colors.primary_hover = hsla(0.39, 0.76, 0.51, 1.0);
        theme.colors.primary_active = hsla(0.39, 0.68, 0.35, 1.0);
        theme.colors.primary_foreground = hsla(0.43, 0.34, 0.08, 1.0);
        theme.colors.selection = hsla(0.39, 0.72, 0.42, 0.24);
        theme.colors.ring = phosphor(0.52);
        theme.colors.link = phosphor(0.54);
        theme.colors.link_hover = phosphor(0.66);
        theme.colors.link_active = phosphor(0.43);
        // semantic states remain dim enough not to read as light panels
        theme.colors.info = hsla(0.53, 0.45, 0.30, 1.0);
        theme.colors.info_hover = hsla(0.53, 0.48, 0.37, 1.0);
        theme.colors.info_active = hsla(0.53, 0.42, 0.24, 1.0);
        theme.colors.info_foreground = gray(0.94);
        theme.colors.success = hsla(0.39, 0.68, 0.38, 1.0);
        theme.colors.success_hover = hsla(0.39, 0.72, 0.46, 1.0);
        theme.colors.success_active = hsla(0.39, 0.62, 0.31, 1.0);
        theme.colors.success_foreground = hsla(0.43, 0.34, 0.08, 1.0);
        theme.colors.warning = hsla(0.12, 0.68, 0.30, 1.0);
        theme.colors.warning_hover = hsla(0.12, 0.72, 0.37, 1.0);
        theme.colors.warning_active = hsla(0.12, 0.62, 0.24, 1.0);
        theme.colors.warning_foreground = gray(0.95);
        theme.colors.danger = hsla(0.0, 0.58, 0.29, 1.0);
        theme.colors.danger_hover = hsla(0.0, 0.62, 0.36, 1.0);
        theme.colors.danger_active = hsla(0.0, 0.54, 0.23, 1.0);
        theme.colors.danger_foreground = gray(0.95);
        // buttons follow the same dark ladder
        theme.colors.button = gray(0.110);
        theme.colors.button_hover = gray(0.155);
        theme.colors.button_active = gray(0.200);
        theme.colors.button_foreground = gray(0.89);
        theme.colors.button_primary = hsla(0.39, 0.72, 0.43, 1.0);
        theme.colors.button_primary_hover = hsla(0.39, 0.76, 0.51, 1.0);
        theme.colors.button_primary_active = hsla(0.39, 0.68, 0.35, 1.0);
        theme.colors.button_primary_foreground = hsla(0.43, 0.34, 0.08, 1.0);
        theme.colors.button_secondary = gray(0.110);
        theme.colors.button_secondary_hover = gray(0.155);
        theme.colors.button_secondary_active = gray(0.200);
        theme.colors.button_secondary_foreground = gray(0.89);
        theme.colors.button_danger = hsla(0.0, 0.54, 0.25, 1.0);
        theme.colors.button_danger_hover = hsla(0.0, 0.58, 0.32, 1.0);
        theme.colors.button_danger_active = hsla(0.0, 0.50, 0.20, 1.0);
        theme.colors.button_danger_foreground = gray(0.95);
        theme.colors.button_info = gray(0.070);
        theme.colors.button_info_hover = gray(0.115);
        theme.colors.button_info_active = gray(0.155);
        theme.colors.button_info_foreground = gray(0.89);
        theme.colors.button_success = hsla(0.39, 0.62, 0.34, 1.0);
        theme.colors.button_success_hover = hsla(0.39, 0.68, 0.42, 1.0);
        theme.colors.button_success_active = hsla(0.39, 0.56, 0.28, 1.0);
        theme.colors.button_success_foreground = hsla(0.43, 0.34, 0.08, 1.0);
        theme.colors.button_warning = hsla(0.12, 0.52, 0.23, 1.0);
        theme.colors.button_warning_hover = hsla(0.12, 0.58, 0.29, 1.0);
        theme.colors.button_warning_active = hsla(0.12, 0.48, 0.18, 1.0);
        theme.colors.button_warning_foreground = gray(0.94);
        // misc controls
        theme.colors.progress_bar = phosphor(0.48);
        theme.colors.slider_bar = hsla(0.39, 0.55, 0.30, 1.0);
        theme.colors.slider_thumb = phosphor(0.54);
        theme.colors.scrollbar = gray(0.0);
        theme.colors.scrollbar_thumb = gray(0.16);
        theme.colors.scrollbar_thumb_hover = gray(0.25);
        theme.colors.switch = gray(0.10);
        theme.colors.switch_thumb = phosphor(0.54);
        theme.colors.sidebar_border = gray(0.13);
        theme.colors.sidebar_foreground = gray(0.89);
        theme.colors.sidebar_accent = hsla(0.39, 0.42, 0.16, 1.0);
        theme.colors.sidebar_accent_foreground = gray(0.94);
        theme.colors.sidebar_primary = hsla(0.39, 0.72, 0.43, 1.0);
        theme.colors.sidebar_primary_foreground = hsla(0.43, 0.34, 0.08, 1.0);
        // charts and named palette entries — dark-first with phosphor signal
        theme.colors.chart_1 = phosphor(0.54);
        theme.colors.chart_2 = gray(0.62);
        theme.colors.chart_3 = gray(0.45);
        theme.colors.chart_4 = gray(0.32);
        theme.colors.chart_5 = gray(0.22);
        theme.colors.chart_bullish = phosphor(0.50);
        theme.colors.chart_bearish = hsla(0.0, 0.56, 0.38, 1.0);
        theme.colors.chart_grid = gray(0.12);
        theme.colors.red = hsla(0.0, 0.55, 0.43, 1.0);
        theme.colors.red_light = hsla(0.0, 0.62, 0.58, 1.0);
        theme.colors.green = phosphor(0.42);
        theme.colors.green_light = phosphor(0.60);
        theme.colors.blue = hsla(0.58, 0.52, 0.48, 1.0);
        theme.colors.blue_light = hsla(0.58, 0.58, 0.64, 1.0);
        theme.colors.yellow = hsla(0.13, 0.70, 0.50, 1.0);
        theme.colors.yellow_light = hsla(0.13, 0.75, 0.64, 1.0);
        theme.colors.magenta = hsla(0.83, 0.48, 0.50, 1.0);
        theme.colors.magenta_light = hsla(0.83, 0.55, 0.64, 1.0);
        theme.colors.cyan = hsla(0.50, 0.52, 0.48, 1.0);
        theme.colors.cyan_light = hsla(0.50, 0.58, 0.63, 1.0);
        // generous rounding across every themed component
        theme.font_family = "Inter".into();
        theme.font_size = px(14.0);
        theme.radius = px(10.0);
        theme.radius_lg = px(16.0);
    });
}

#[derive(Clone, Copy, PartialEq)]
enum TrimSide {
    Start,
    End,
}

struct Studio {
    engine: CommandEngine,
    project_path: Option<PathBuf>,
    selected_clip: Option<String>,
    screen_recording: Option<(std::process::Child, std::path::PathBuf, std::time::Instant)>,
    playhead: f64,
    playing: bool,
    px_per_second: f32,
    preview: Option<ImageSource>,
    preview_at: f64,
    preview_cache: std::collections::HashMap<u32, std::sync::Arc<gpui::RenderImage>>,
    preview_cache_order: std::collections::VecDeque<u32>,
    prefetch_in_flight: std::collections::HashSet<u32>,
    snapping_enabled: bool,
    show_help: bool,
    show_settings: bool,
    show_export: bool,
    status: SharedString,
    focus_handle: FocusHandle,
    timeline_bounds: Option<Bounds<Pixels>>,
    preview_bounds: Option<Bounds<Pixels>>,
    preview_img_bounds: Option<Bounds<Pixels>>,
    preview_dragging: bool,
    kf_section_open: bool,
    show_transition_picker: bool,
    show_effect_picker: bool,
    guide_mode: u8,
    transcribing: bool,
    drag_origin: Option<(gpui::Point<gpui::Pixels>, String)>,
    drag_base_transform: Option<(f64, f64)>,
    kf_dragging: Option<(String, usize)>,
    kf_graph_bounds: std::collections::HashMap<String, Bounds<Pixels>>,
    context_menu: Option<(f32, f32, String)>,
    track_menu: Option<(f32, f32, String)>,
    ruler_bounds: Option<Bounds<Pixels>>,
    dragging_clip: Option<(String, f64)>,
    dragging_kf: Option<(String, usize, usize, f64, f64, f64)>,
    // (clip_id, track_index, right_point_index, handle 0|1) — bezier control
    // handle drags keep the mapping simple because handles move in segment
    // space, not absolute curve space
    dragging_kf_handle: Option<(String, usize, usize, u8)>,
    snap_line: Option<f64>,
    marquee: Option<(f32, f32, f32, f32)>,
    press_pos: Option<(f32, f32)>,
    last_clip_click: Option<(String, std::time::Instant)>,
    motion_track_mask_target: bool,
    trimming_clip: Option<(String, TrimSide)>,
    timeline_scroll: f32,
    window_width: f32,
    window_height: f32,
    clipboard: Vec<(String, rustcut::model::Clip)>,
    multi_selection: Vec<String>,
    waveforms: std::collections::HashMap<String, Option<ImageSource>>,
    filmstrips: std::collections::HashMap<String, Option<(f64, Vec<ImageSource>)>>,
    pool_durations: std::collections::HashMap<String, f64>,
    filmstrip_pending: std::collections::HashSet<String>,
    waveform_pending: std::collections::HashSet<String>,
    proxy_pending: std::collections::HashSet<String>,
    dirty_since: Option<std::time::Instant>,
    new_project_confirm_until: Option<std::time::Instant>,
    last_autosave: std::time::Instant,
    offline_media: std::collections::HashSet<String>,
    text_input: Entity<InputState>,
    text_input_clip: Option<String>,
    rename_input: Entity<InputState>,
    rename_input_clip: Option<String>,
    export_progress: Option<Arc<rustcut::render::ffmpeg::ExportProgress>>,
    export_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    export_in: Option<f64>,
    export_out: Option<f64>,
    export_format: String,
    export_quality: usize,
    export_size: usize,
    export_stream_copy: bool,
    compare_view: bool,
    export_platform: usize,
    scrubbing: bool,
    audio_playback: Option<rustcut::audio_playback::AudioPlayback>,
    audio_retry_after: Option<std::time::Instant>,
    audio_mix_ready: bool,
    audio_mix_dirty: bool,
    _text_sub: Subscription,
    playback_anchor: Option<(std::time::Instant, f64)>,
    playback_rate: f64,
    loop_playback: bool,
    render_in_flight: bool,
    render_generation: u64,
    // persistent ffmpeg decode streaming composited frames during 1x forward
    // playback — the difference between a respawning-per-frame slideshow and
    // actual realtime preview; killed on any discontinuity (seek, pause,
    // edit, rate change, compare mode)
    preview_stream: Option<PreviewStream>,
    stream_frames: std::collections::BTreeMap<u64, Vec<u8>>,
    stream_generation: u64,
    control_rx: std::sync::mpsc::Receiver<String>,
    opacity_slider: Entity<SliderState>,
    volume_slider: Entity<SliderState>,
    _slider_subs: Vec<Subscription>,
}

/// Cache path for a media proxy, keyed by content identity so stale proxies
/// are never reused after the source file changes.
fn proxy_cache_path(path: &str) -> std::path::PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    if let Ok(meta) = std::fs::metadata(path) {
        meta.modified().ok().hash(&mut hasher);
        meta.len().hash(&mut hasher);
    }
    std::env::temp_dir().join(format!("rustcut-proxy-{:x}.mp4", hasher.finish()))
}

fn is_still_image_codec(codec: Option<&str>) -> bool {
    matches!(
        codec,
        Some(
            "png" | "mjpeg" | "bmp" | "webp" | "tiff" | "qoi" | "dds" | "jpegxl"
                | "ppm" | "pgm" | "targa" | "exr" | "jpeg2000"
        )
    )
}

impl Studio {
    fn new(project_path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let project = project_path
            .as_ref()
            .and_then(|path| load_project_recovering(path).ok().map(|(project, _)| project))
            .unwrap_or_else(demo_project);
        let initial_playhead = initial_playhead(&project);
        let opacity_slider = cx.new(|_| {
            SliderState::new().min(0.0).max(1.0).default_value(1.0).step(0.01)
        });
        let volume_slider = cx.new(|_| {
            SliderState::new().min(0.0).max(2.0).default_value(1.0).step(0.01)
        });
        let text_input = cx.new(|cx| InputState::new(window, cx).placeholder("text"));
        let text_sub = cx.subscribe(&text_input, |this, _state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(clip_id) = this.text_input_clip.clone()
                    && this.selected_clip.as_deref() == Some(clip_id.as_str()) {
                        let value = this.text_input.read(cx).value().to_string();
                        // Programmatic synchronization also emits Change; only
                        // write when the model genuinely differs, or opening a
                        // text clip would create a no-op undo step.
                        let unchanged = this
                            .project()
                            .find_clip(&clip_id)
                            .map(|(_, clip)| clip.text_content.as_deref() == Some(value.as_str()))
                            .unwrap_or(true);
                        if !unchanged {
                            this.execute(Command::SetTextContent { clip_id, text: value }, cx);
                        }
                    }
        });
        let rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("clip name"));
        let rename_sub = cx.subscribe(&rename_input, |this, _state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(clip_id) = this.rename_input_clip.clone()
                    && this.selected_clip.as_deref() == Some(clip_id.as_str()) {
                        let value = this.rename_input.read(cx).value().to_string();
                        // guard against programmatic sync loops: only execute
                        // when the name actually differs from the clip's
                        let unchanged = this
                            .project()
                            .find_clip(&clip_id)
                            .map(|(_, clip)| clip.name == value || (clip.name.is_empty() && clip.id == value))
                            .unwrap_or(true);
                        if !value.trim().is_empty() && !unchanged {
                            this.execute(Command::RenameClip { clip_id, name: value }, cx);
                        }
                    }
        });
        let mut subs = vec![rename_sub];
        subs.push(cx.subscribe(&opacity_slider, |this, _state, event: &SliderEvent, cx| {
            if matches!(event, SliderEvent::Change(_))
                && let Some(clip_id) = this.selected_clip.clone() {
                    let value = this.opacity_slider.read(cx).value().start() as f64;
                    if !this.write_property(&clip_id, "opacity", value, cx) {
                        this.execute(Command::SetOpacity { clip_id, opacity: value }, cx);
                    }
                }
        }));
        subs.push(cx.subscribe(&volume_slider, |this, _state, event: &SliderEvent, cx| {
            if matches!(event, SliderEvent::Change(_))
                && let Some(clip_id) = this.selected_clip.clone() {
                    let value = this.volume_slider.read(cx).value().start() as f64;
                    this.execute(Command::SetVolume { clip_id, volume: value }, cx);
                }
        }));
        let mut this = Self {
            engine: CommandEngine::new(project),
            project_path,
            selected_clip: None,
            screen_recording: None,
            playhead: initial_playhead,
            playing: false,
            px_per_second: 80.0,
            preview: None,
            preview_at: -1.0,
            preview_cache: std::collections::HashMap::new(),
            preview_cache_order: std::collections::VecDeque::new(),
            prefetch_in_flight: std::collections::HashSet::new(),
            snapping_enabled: true,
            show_help: false,
            show_settings: false,
            show_export: false,
            status: "ready".into(),
            focus_handle: cx.focus_handle(),
            timeline_bounds: None,
            preview_bounds: None,
            preview_img_bounds: None,
            preview_dragging: false,
            kf_section_open: false,
            show_transition_picker: false,
            show_effect_picker: false,
            guide_mode: 0,
            transcribing: false,
            drag_origin: None,
            drag_base_transform: None,
            kf_dragging: None,
            kf_graph_bounds: std::collections::HashMap::new(),
            context_menu: None,
            track_menu: None,
            ruler_bounds: None,
            dragging_clip: None,
            dragging_kf: None,
            dragging_kf_handle: None,
            snap_line: None,
            marquee: None,
            press_pos: None,
            last_clip_click: None,
            motion_track_mask_target: false,
            trimming_clip: None,
            timeline_scroll: 0.0,
            window_width: 1500.0,
            window_height: 950.0,
            clipboard: Vec::new(),
            multi_selection: Vec::new(),
            waveforms: std::collections::HashMap::new(),
            filmstrips: std::collections::HashMap::new(),
            pool_durations: std::collections::HashMap::new(),
            filmstrip_pending: std::collections::HashSet::new(),
            waveform_pending: std::collections::HashSet::new(),
            proxy_pending: std::collections::HashSet::new(),
            dirty_since: None,
            new_project_confirm_until: None,
            last_autosave: std::time::Instant::now(),
            offline_media: std::collections::HashSet::new(),
            text_input,
            text_input_clip: None,
            rename_input,
            rename_input_clip: None,
            export_progress: None,
            export_cancel: None,
            export_in: None,
            export_out: None,
            export_format: "mp4".into(),
            export_quality: 1,
            export_stream_copy: false,
            compare_view: false,
            export_platform: 0,
            export_size: 0,
            scrubbing: false,
            audio_playback: None,
            audio_retry_after: None,
            audio_mix_ready: false,
            audio_mix_dirty: true,
            _text_sub: text_sub,
            playback_anchor: None,
            preview_stream: None,
            stream_frames: std::collections::BTreeMap::new(),
            stream_generation: 0,
            playback_rate: 1.0,
            loop_playback: false,
            render_in_flight: false,
            render_generation: 0,
            control_rx: spawn_control_listener(),
            opacity_slider,
            volume_slider,
            _slider_subs: subs,
        };
        // project-restored assets never pass through import_to_pool, so
        // their durations are unknown — probe them once in the background
        // and the bin badges fade in as results land
        let probe_paths: Vec<String> = {
            let project = this.project();
            let mut seen = std::collections::HashSet::new();
            let mut paths = Vec::new();
            for asset in &project.media_pool {
                if seen.insert(asset.path.clone()) {
                    paths.push(asset.path.clone());
                }
            }
            for track in &project.tracks {
                for clip in &track.clips {
                    if seen.insert(clip.asset.path.clone()) {
                        paths.push(clip.asset.path.clone());
                    }
                }
            }
            paths
        };
        let this_project_dir = this
            .project_path
            .as_ref()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        // media paths inside project files resolve relative to the project
        // location, not the process cwd — probe the same resolved target the
        // renderer reads, or every relative asset silently fails the probe
        let base_dir = this_project_dir.clone();
        cx.spawn(async move |this, cx| {
            let mut found = Vec::new();
            for path in probe_paths {
                if path.starts_with("http") || path.starts_with("rtsp") || path.starts_with("rtmp") {
                    continue;
                }
                let raw = std::path::PathBuf::from(&path);
                let fs_path = if raw.is_absolute() {
                    raw
                } else if let Some(base) = &base_dir {
                    base.join(&raw)
                } else {
                    raw
                };
                let duration = if rustcut::lottie::is_lottie_json(&fs_path) {
                    rustcut::lottie::probe(&fs_path)
                        .ok()
                        .map(|info| info.frames as f64 / info.fps.max(1.0))
                } else {
                    rustcut::media::probe_media_lenient(&fs_path)
                        .ok()
                        .map(|info| info.duration)
                        .filter(|d| d.is_finite() && *d > 0.0)
                };
                if let Some(secs) = duration {
                    found.push((path, secs));
                }
            }
            if !found.is_empty() {
                this.update(cx, |this, cx| {
                    for (path, secs) in found {
                        this.pool_durations.insert(path, secs);
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        this.render_preview_frame(cx);
        this.start_playback_clock(window, cx);
        this
    }

    fn project(&self) -> &Project {
        self.engine.project()
    }

    fn duration(&self) -> f64 {
        self.project()
            .tracks
            .iter()
            .flat_map(|track| track.clips.iter())
            .map(rustcut::model::Clip::end)
            .fold(0.0_f64, f64::max)
    }

    /// The studio's single 33ms heartbeat: playback advancement, audio
    /// transport sync, autosave timing, control-command draining and
    /// export progress all multiplex onto this one task. The playhead is
    /// wall-clock anchored (`anchor + elapsed × rate`) rather than
    /// tick-integrated, so timer jitter never accumulates drift and the
    /// position stays sample-accurate against the audio stream.
    fn start_playback_clock(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(33)).await;
                let alive = this.update(cx, |this, cx| {
                    // audio follows playback state
                    // audio plays only forward — reverse shuttle is silent,
                    // matching every NLE's J-key behavior
                    let audio_retry_due = this
                        .audio_retry_after
                        .map(|instant| instant <= std::time::Instant::now())
                        .unwrap_or(true);
                    if this.playing
                        && this.playback_rate > 0.0
                        && this.audio_playback.is_none()
                        && audio_retry_due
                    {
                        if this.audio_mix_dirty {
                            this.rebuild_audio_mix(cx);
                        } else {
                            this.start_audio();
                        }
                    } else if (!this.playing || this.playback_rate < 0.0)
                        && this.audio_playback.is_some()
                    {
                        this.stop_audio();
                    }
                    if let Some(progress) = &this.export_progress {
                        this.status = format!(
                            "exporting {} {:.0}%",
                            progress.stage(),
                            progress.fraction() * 100.0
                        )
                        .into();
                        cx.notify();
                    }
                    while let Ok(command_line) = this.control_rx.try_recv() {
                        this.handle_control_command(&command_line, cx);
                    }
                    // iMovie never loses work: autosave the project to a
                    // sibling .autosave file a few seconds after the last edit
                    if this.dirty_since.is_some() && this.project_path.is_some() {
                        let since = this.dirty_since.unwrap();
                        if since.elapsed() > Duration::from_secs(5)
                            && this.last_autosave.elapsed() > Duration::from_secs(10)
                            && let Some(path) = &this.project_path {
                                let backup = path.with_extension("autosave.json");
                                if let Ok(json) = serde_json::to_vec_pretty(this.project())
                                    && std::fs::write(&backup, json).is_ok() {
                                        this.dirty_since = None;
                                        this.last_autosave = std::time::Instant::now();
                                    }
                            }
                    }
                    if this.playing {
                        if let Some((instant, anchor)) = this.playback_anchor {
                            let duration = this.duration();
                            if duration > 0.0 {
                                let raw = anchor + instant.elapsed().as_secs_f64() * this.playback_rate;
                                // loop playback within in/out points: reaching
                                // the out-point jumps back to the in-point
                                // instead of stopping (toggle: ctrl+l)
                                if this.loop_playback
                                    && let (Some(in_point), Some(out_point)) =
                                        (this.export_in, this.export_out)
                                    && out_point > in_point
                                    && raw >= out_point {
                                        this.playback_anchor = Some((
                                            std::time::Instant::now(),
                                            in_point,
                                        ));
                                        this.playhead = in_point;
                                        this.render_preview_frame(cx);
                                        cx.notify();
                                        return;
                                    }
                                if raw >= duration {
                                    // CapCut stops at the end of the timeline instead of looping
                                    this.playhead = duration;
                                    this.playing = false;
                                    this.playback_anchor = None;
                                    this.stop_audio();
                                } else if raw <= 0.0 && this.playback_rate < 0.0 {
                                    this.playhead = 0.0;
                                    this.playing = false;
                                    this.playback_anchor = None;
                                } else {
                                    this.playhead = raw.max(0.0);
                                }
                            }
                            // persistent-stream playback: at 1x forward a
                            // single ffmpeg decodes the whole composition
                            // continuously — no per-frame process spawns.
                            // Any discontinuity (seek/pause/edit/rate/compare)
                            // falls back to the frame-at-a-time path.
                            let stream_viable = this.playing
                                && (this.playback_rate - 1.0).abs() < 0.001
                                && !this.compare_view;
                            if !stream_viable && this.preview_stream.is_some() {
                                this.preview_stream = None;
                                this.stream_frames.clear();
                            }
                            if this.preview_stream.is_some()
                                && this.stream_generation != this.render_generation
                            {
                                this.preview_stream = None;
                                this.stream_frames.clear();
                            }
                            // a suspended stream whose coverage still
                            // contains the playhead resumes in place; a
                            // discontinued one (scrubbed backwards past its
                            // buffer, generation mismatch handled above) is
                            // dropped so a fresh one spawns below
                            if stream_viable
                                && let Some(stream) = &this.preview_stream
                            {
                                let coverage_ok =
                                    this.playhead >= stream.start_time - 0.05;
                                if coverage_ok {
                                    stream.resume();
                                } else {
                                    this.preview_stream = None;
                                    this.stream_frames.clear();
                                }
                            }
                            if stream_viable && this.preview_stream.is_none() {
                                let config = ExportConfig {
                                    preview_scale: 0.5,
                                    ..ExportConfig::default()
                                };
                                if let Ok(Some(stream)) = start_primary_preview_stream(
                                    &this.project().clone(),
                                    this.playhead,
                                    &config,
                                ) {
                                    this.stream_generation = this.render_generation;
                                    this.stream_frames.clear();
                                    this.preview_stream = Some(stream);
                                }
                            }
                            let mut streamed = false;
                            if let Some(stream) = &this.preview_stream {
                                let fps = stream.frame_rate.max(1.0);
                                let start = stream.start_time;
                                let width = stream.width;
                                let height = stream.height;
                                // Pull only a small realtime lookahead from the
                                // decoder. Draining every queued frame lets
                                // ffmpeg render arbitrarily far into the future
                                // at maximum CPU; leaving the bounded channel
                                // full applies backpressure instead.
                                let current_index =
                                    ((this.playhead - start).max(0.0) * fps).floor() as u64;
                                let lookahead_frames = (fps * 0.35).ceil() as u64;
                                let wanted_through = current_index + lookahead_frames;
                                loop {
                                    let buffered_through = this
                                        .stream_frames
                                        .keys()
                                        .next_back()
                                        .copied()
                                        .unwrap_or(0);
                                    if buffered_through >= wanted_through {
                                        break;
                                    }
                                    match stream.try_recv() {
                                        Ok((index, bytes)) => {
                                            this.stream_frames.insert(index, bytes);
                                        }
                                        Err(_) => break,
                                    }
                                }
                                let cutoff = this.playhead - 0.75;
                                this.stream_frames
                                    .retain(|index, _| start + *index as f64 / fps > cutoff);
                                let tolerance = 0.5 / fps;
                                let lag_window = 4.0 / fps;
                                let selected = this
                                    .stream_frames
                                    .iter()
                                    .rfind(|(index, _)| {
                                        let ft = start + **index as f64 / fps;
                                        ft <= this.playhead + tolerance
                                            && ft >= this.playhead - lag_window
                                    })
                                    .map(|(index, bytes)| (*index, bytes.clone()));
                                if let Some((index, bytes)) = selected {
                                    let frame_time = start + index as f64 / fps;
                                    if (frame_time - this.preview_at).abs() > 0.001
                                        && let Some(image) =
                                            rgba_to_render_image(width, height, &bytes)
                                    {
                                        this.preview =
                                            Some(gpui::ImageSource::Render(image));
                                        this.preview_at = frame_time;
                                        streamed = true;
                                    }
                                }
                            }
                            if !streamed {
                                this.render_preview_frame(cx);
                            }
                            this.follow_playhead();
                            cx.notify();
                        } else {
                            this.playback_anchor =
                                Some((std::time::Instant::now(), this.playhead));
                        }
                    } else {
                        this.playback_anchor = None;
                        // pause freezes the decoder with SIGSTOP instead of
                        // killing it: resuming playback at the same position
                        // continues exactly where it left off — no 0.5s
                        // process+graph restart per spacebar press. scrubbing
                        // or editing still drops the stream outright.
                        if let Some(stream) = &this.preview_stream {
                            stream.suspend();
                        }
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn ripple_trim_to_playhead(&mut self, start_side: bool, cx: &mut Context<Self>) {
        // q/w — the fastest editing shortcut in CapCut/Premiere: trim the clip
        // under the playhead so it starts (q) or ends (w) exactly at the
        // playhead and ripple everything downstream closed
        let project = self.project().clone();
        let playhead = self.playhead;
        // the selected clip when it spans the playhead, otherwise the topmost
        // visual clip — audio-only tracks are the fallback, never the first
        // pick, because q/w is a picture-editing gesture 95% of the time
        let spans = |clip: &rustcut::model::Clip| {
            clip.timeline_start < playhead && playhead < clip.timeline_start + clip.duration
        };
        let mut hit = None;
        if let Some(selected) = &self.selected_clip
            && let Some((track, clip)) = project.find_clip(selected)
            && spans(clip)
            && !track.locked
        {
            hit = Some((track.id.clone(), clip.clone()));
        }
        if hit.is_none() {
            for track in project.tracks.iter().rev() {
                if track.kind == rustcut::model::TrackKind::Audio {
                    continue;
                }
                for clip in &track.clips {
                    if spans(clip) && !track.locked {
                        hit = Some((track.id.clone(), clip.clone()));
                        break;
                    }
                }
                if hit.is_some() {
                    break;
                }
            }
        }
        if hit.is_none() {
            for track in project.tracks.iter().rev() {
                for clip in &track.clips {
                    if spans(clip) && !track.locked {
                        hit = Some((track.id.clone(), clip.clone()));
                        break;
                    }
                }
                if hit.is_some() {
                    break;
                }
            }
        }
        let Some((track_id, clip)) = hit else {
            self.status = "no clip under the playhead to ripple-trim".into();
            cx.notify();
            return;
        };
        let clip_end = clip.timeline_start + clip.duration;
        let mut commands = Vec::new();
        let removed = if start_side {
            // q: drop everything before the playhead — the clip keeps its
            // trimmed tail but slides back to where it started, downstream
            // clips close up behind it
            commands.push(Command::TrimClip {
                clip_id: clip.id.clone(),
                new_timeline_start: playhead,
                new_end: clip_end,
            });
            playhead - clip.timeline_start
        } else {
            // w: drop everything after the playhead — the clip just ends
            // earlier, downstream closes the opened gap
            commands.push(Command::TrimClip {
                clip_id: clip.id.clone(),
                new_timeline_start: clip.timeline_start,
                new_end: playhead,
            });
            clip_end - playhead
        };
        if removed.abs() > 0.000_1 {
            let shift = -removed;
            if start_side {
                // slide the trimmed clip back to its original position
                commands.push(Command::MoveClip {
                    clip_id: clip.id.clone(),
                    target_track_id: track_id.clone(),
                    new_start: clip.timeline_start,
                });
            }
            let ripple_point = clip_end;
            // capture follower positions BEFORE the trim is applied
            let followers: Vec<(String, f64)> = project
                .tracks
                .iter()
                .find(|t| t.id == track_id)
                .map(|t| {
                    t.clips
                        .iter()
                        .filter(|c| c.id != clip.id && c.timeline_start >= ripple_point - 0.000_1)
                        .map(|c| (c.id.clone(), c.timeline_start))
                        .collect()
                })
                .unwrap_or_default();
            for (follower_id, follower_start) in followers {
                commands.push(Command::MoveClip {
                    clip_id: follower_id,
                    target_track_id: track_id.clone(),
                    new_start: (follower_start + shift).max(0.0),
                });
            }
        }
        self.execute(Command::Batch { commands }, cx);
        self.status = if start_side {
            "ripple-trimmed clip start to playhead (q)".into()
        } else {
            "ripple-trimmed clip end to playhead (w)".into()
        };
        cx.notify();
    }

    fn jump_to_edit_point(&mut self, forward: bool, cx: &mut Context<Self>) {
        // up/down — jump between edit points (clip boundaries), the standard
        // tape-navigation shortcut in every pro NLE
        let mut points: Vec<f64> = self
            .project()
            .tracks
            .iter()
            .flat_map(|t| {
                t.clips
                    .iter()
                    .flat_map(|c| [c.timeline_start, c.timeline_start + c.duration])
            })
            .collect();
        points.push(0.0);
        points.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        points.dedup_by(|a, b| (*a - *b).abs() < 0.000_1);
        let playhead = self.playhead;
        let target = if forward {
            points.iter().copied().find(|p| *p > playhead + 0.000_1)
        } else {
            points
                .iter()
                .copied()
                .rev()
                .find(|p| *p < playhead - 0.000_1)
        };
        if let Some(point) = target {
            self.scrub_to(point, cx);
        }
    }

    fn prefetch_preview_frames(&mut self, cx: &mut Context<Self>) {
        // Normal-speed forward playback already has a persistent composited
        // decode stream. Spawning the per-frame lookahead renderer alongside
        // it duplicates the same compositing work in several concurrent
        // ffmpeg processes; keep prefetching for paused/scrubbing workflows
        // and for modes the stream cannot represent.
        if self.playing
            && (self.playback_rate - 1.0).abs() < 0.001
            && !self.compare_view
        {
            return;
        }
        // warm the frame cache just ahead of the playhead during playback —
        // sequential playback means the future frames are perfectly
        // predictable, so hiding the ffmpeg latency behind pipelining is the
        // difference between a slideshow and a watchable preview
        // pipeline up to three concurrent frame renders — one-at-a-time
        // prefetch tops out at a few fps because each render costs
        // 100-700ms while playback needs a frame every 33ms; the cores are
        // idle either way, so overlapping the ffmpeg spawns is nearly free
        // throughput
        const MAX_CONCURRENT: usize = 3;
        let duration = self.duration();
        // follow the transport: reverse shuttle (jkl) needs frames behind
        // the playhead, and faster rates need a longer runway
        let sign = if self.playback_rate < 0.0 { -1.0 } else { 1.0 };
        let stretch = self.playback_rate.abs().max(1.0);
        for ahead in [0.1f64, 0.2, 0.3, 0.45, 0.6, 0.75] {
            if self.prefetch_in_flight.len() >= MAX_CONCURRENT {
                break;
            }
            let t = self.playhead + ahead * sign * stretch;
            if t < 0.0 || t >= duration {
                continue;
            }
            let key = (t * 30.0).round() as u32;
            if self.preview_cache.contains_key(&key) || self.prefetch_in_flight.contains(&key) {
                continue;
            }
            self.prefetch_in_flight.insert(key);
            let generation = self.render_generation;
            let project = self.project().clone();
            let time = t;
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let config = ExportConfig {
                            preview_scale: 0.5,
                            ..ExportConfig::default()
                        };
                        render_preview_ppm(&project, time, &config)
                            .ok()
                            .and_then(|ppm| ppm_to_render_image(&ppm).map(|img| (img, time)))
                    })
                    .await;
                this.update(cx, |this, cx| {
                    let key = (time * 30.0).round() as u32;
                    this.prefetch_in_flight.remove(&key);
                    if generation != this.render_generation {
                        if this.playing {
                            this.prefetch_preview_frames(cx);
                        }
                        return;
                    }
                    if let Some((image, _rendered_time)) = result {
                        if !this.preview_cache.contains_key(&key) {
                            this.preview_cache_order.push_back(key);
                        }
                        this.preview_cache.insert(key, image);
                        while this.preview_cache_order.len() > 48 {
                            if let Some(evict) = this.preview_cache_order.pop_front() {
                                this.preview_cache.remove(&evict);
                            }
                        }
                    }
                    if this.playing {
                        this.prefetch_preview_frames(cx);
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    /// Renders one preview frame for the current playhead position.
    ///
    /// Frame routing, in priority order: (1) the persistent stream's
    /// output when it covers this position — free, already decoded;
    /// (2) the cached frame at this timestamp — free, already rendered;
    /// (3) a fresh per-frame render, dispatched at reduced resolution
    /// while the user is actively scrubbing and at full resolution once
    /// the playhead rests. Scrub-time renders race each other freely
    /// because a generation counter discards everything but the newest
    /// request — the cache only ever fills forward.
    fn render_preview_frame(&mut self, cx: &mut Context<Self>) {
        if (self.preview_at - self.playhead).abs() < 0.000_001 {
            return;
        }
        if self.render_in_flight {
            return;
        }
        // serve scrubbed-back-to frames instantly — stepping back and forth
        // over the same frames must not respawn ffmpeg every time
        let cache_key = (self.playhead * 30.0).round() as u32;
        if let Some(cached) = self.preview_cache.get(&cache_key) {
            self.preview = Some(cached.clone().into());
            self.preview_at = self.playhead;
            cx.notify();
            return;
        }
        self.render_in_flight = true;
        let generation = self.render_generation;
        let project = self.project().clone();
        let time = self.playhead;
        let compare = self.compare_view;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let config = ExportConfig {
                        preview_scale: 0.5,
                        ..ExportConfig::default()
                    };
                    let rendered = render_preview_ppm(&project, time, &config).ok();
                    if let Some(ppm) = rendered {
                        // compare mode renders the untreated project too and
                        // bakes a split view: left original, right graded
                        let ppm = if compare {
                            let stripped = stripped_compare_project(&project);
                            match render_preview_ppm(&stripped, time, &config).ok() {
                                Some(before) => merge_compare_ppm(&before, &ppm).unwrap_or(ppm),
                                None => ppm,
                            }
                        } else {
                            ppm
                        };
                        ppm_to_render_image(&ppm).map(|img| (img, time))
                    } else {
                        None
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                this.render_in_flight = false;
                // drop frames rendered from a pre-edit project — otherwise a
                // mutation mid-render reinserts stale pixels into the fresh
                // cache and the preview lies about the edit
                if generation != this.render_generation {
                    // A project switch can invalidate a render that was
                    // already in flight. Dropping it is correct, but the
                    // current project still needs a fresh request; otherwise
                    // reopening a project can strand the preview on the
                    // "no frame" empty state until the user manually scrubs.
                    if (this.preview_at - this.playhead).abs() > 0.05 {
                        this.render_preview_frame(cx);
                    } else if this.playing {
                        this.prefetch_preview_frames(cx);
                    }
                    return;
                }
                if let Some((image, rendered_time)) = result {
                    let key = (rendered_time * 30.0).round() as u32;
                    if !this.preview_cache.contains_key(&key) {
                        this.preview_cache_order.push_back(key);
                    }
                    this.preview_cache.insert(key, image.clone());
                    while this.preview_cache_order.len() > 48 {
                        if let Some(evict) = this.preview_cache_order.pop_front() {
                            this.preview_cache.remove(&evict);
                        }
                    }
                    this.preview = Some(gpui::ImageSource::Render(image));
                    this.preview_at = rendered_time;
                    cx.notify();
                }
                if (this.preview_at - this.playhead).abs() > 0.05 {
                    this.render_preview_frame(cx);
                }
                // warm the lookahead even when paused — otherwise pressing
                // play stutters through cold frames until the pipeline fills
                this.prefetch_preview_frames(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Keep the playhead inside the timeline viewport. Shared by the
    /// playback loop and manual scrubbing — without this a scrub while
    /// paused can leave the playhead off-screen with no visual anchor.
    fn follow_playhead(&mut self) {
        let width_px = (self.window_width
            - self.media_bin_width()
            - self.inspector_width()
            - self.track_header_width()
            - 60.0)
        .max(200.0);
        let playhead_px = (self.playhead as f32) * self.px_per_second;
        if playhead_px - self.timeline_scroll > width_px * 0.8 {
            self.timeline_scroll = (playhead_px - width_px * 0.2).max(0.0);
        } else if playhead_px < self.timeline_scroll + width_px * 0.1 {
            self.timeline_scroll = (playhead_px - width_px * 0.3).max(0.0);
        }
    }

    fn start_playback(&mut self, cx: &mut Context<Self>) {
        if self.duration() <= 0.0 {
            self.playing = false;
            self.status = "timeline is empty — import media before playback".into();
        } else {
            self.playing = true;
            self.playback_anchor = Some((std::time::Instant::now(), self.playhead));
        }
        cx.notify();
    }

    fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        if self.playing {
            self.playing = false;
            cx.notify();
        } else {
            self.start_playback(cx);
        }
    }

    /// Moves the playhead and reconciles every derived surface: stream
    /// discontinuity (the ordered decoder cannot jump backward), audio
    /// transport, cache lookup, render dispatch. This is the single
    /// funnel all position changes pass through — keys, clicks, control
    /// commands — precisely so the invalidation logic lives in one place.
    fn scrub_to(&mut self, time: f64, cx: &mut Context<Self>) {
        self.preview_stream = None;
        self.stream_frames.clear();
        self.stop_audio();
        self.playhead = time.clamp(0.0, self.duration());
        self.follow_playhead();
        if self.playing {
            self.playback_anchor = Some((std::time::Instant::now(), self.playhead));
        }
        self.preview_at = -1.0;
        self.render_preview_frame(cx);
        cx.notify();
    }

    fn execute(&mut self, command: Command, cx: &mut Context<Self>) {
        match self.engine.execute(command) {
            Ok(()) => {
                self.status = "edit applied".into();
                self.audio_mix_dirty = true;
                self.dirty_since = Some(std::time::Instant::now());
                // drop dangling selection entries for clips the edit removed
                if let Some(sel) = self.selected_clip.clone()
                    && self.project().find_clip(&sel).is_none() {
                        self.selected_clip = None;
                    }
                let existing: std::collections::HashSet<String> = self
                    .project()
                    .tracks
                    .iter()
                    .flat_map(|t| t.clips.iter().map(|c| c.id.clone()))
                    .collect();
                self.multi_selection.retain(|id| existing.contains(id));
                if self.dragging_clip.is_none() {
                    self.preview_at = -1.0;
                    self.preview_cache.clear();
        self.render_generation += 1;
                self.zoom_timeline_to_fit();
                    self.preview_cache_order.clear();
                    self.render_preview_frame(cx);
                }
            }
            Err(error) => {
                self.status = format!("edit rejected: {error}").into();
            }
        }
        cx.notify();
    }

    fn render_settings_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        if !self.show_settings {
            return div().into_any_element();
        }
        let project = self.project();
        let mut panel = v_flex().gap_3().p_5();
        panel = panel.child(
            h_flex()
                .w_full()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(38.0))
                        .h(px(38.0))
                        .rounded(px(12.0))
                        .bg(theme.accent.opacity(0.20))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(KitIconName::Settings),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .child(
                            div()
                                .text_lg()
                                .font_weight(gpui::FontWeight::BOLD)
                                .child("Project settings"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Canvas, playback and editor behavior"),
                        ),
                )
                .child(
                    Button::new("settings-close")
                        .icon(KitIconName::X)
                        .tooltip("close settings")
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_settings = false;
                            cx.notify();
                        })),
                ),
        );
        // canvas size presets
        let mut size_row = h_flex().gap_1().items_center().flex_wrap();
        size_row = size_row.child(
            div()
                .w(px(130.0))
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("canvas"),
        );
        for (label, w, h) in [
            ("16:9 720p", 1280u32, 720u32),
            ("16:9 1080p", 1920, 1080),
            ("9:16 vertical", 720, 1280),
            ("1:1 square", 1080, 1080),
            ("4:5 social", 1080, 1350),
        ] {
            let current = project.canvas.width == w && project.canvas.height == h;
            size_row = size_row.child(
                Button::new(format!("set-canvas-{w}x{h}"))
                    .label(label)
                    .xsmall()
                    .when(current, |b| b.primary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let background = this.project().canvas.background.clone();
                        this.execute(Command::SetCanvas { width: w, height: h, background }, cx);
                        cx.notify();
                    })),
            );
        }
        panel = panel.child(size_row);
        // frame rate
        let mut fps_row = h_flex().gap_1().items_center().flex_wrap();
        fps_row = fps_row.child(
            div()
                .w(px(130.0))
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("frame rate"),
        );
        for fps in [24.0f64, 25.0, 30.0, 50.0, 60.0] {
            let current = (project.frame_rate - fps).abs() < 0.01;
            fps_row = fps_row.child(
                Button::new(format!("set-fps-{fps}"))
                    .label(format!("{fps}"))
                    .xsmall()
                    .when(current, |b| b.primary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.execute(Command::SetFrameRate { frame_rate: fps }, cx);
                        cx.notify();
                    })),
            );
        }
        panel = panel.child(fps_row);
        // draft cover/poster frame — CapCut exposes this as the project cover
        let cover_label = project
            .cover_time
            .map(|time| format!("cover {time:.2}s"))
            .unwrap_or_else(|| "cover auto".into());
        panel = panel.child(
            h_flex()
                .gap_1()
                .items_center()
                .flex_wrap()
                .child(
                    div()
                        .w(px(130.0))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(cover_label),
                )
                .child(
                    Button::new("cover-set-playhead")
                        .label("set at playhead")
                        .tooltip("use the current frame as the project cover")
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            let time = this.playhead;
                            this.execute(Command::SetCoverTime { cover_time: Some(time) }, cx);
                        })),
                )
                .child(
                    Button::new("cover-clear")
                        .label("auto")
                        .tooltip("use the first frame as the project cover")
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.execute(Command::SetCoverTime { cover_time: None }, cx);
                        })),
                )
                .child(
                    Button::new("cover-export")
                        .label("export png")
                        .tooltip("render the project cover frame as a png")
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.export_cover_image(cx);
                        })),
                ),
        );
        // editor toggles
        let snapping = self.snapping_enabled;
        let guides = self.guide_mode;
        let mut toggle_row = h_flex().gap_1().items_center().flex_wrap();
        toggle_row = toggle_row.child(
            div()
                .w(px(130.0))
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("editor"),
        );
        toggle_row = toggle_row.child(
            Button::new("set-toggle-snapping")
                .label(if snapping { "snapping: on" } else { "snapping: off" })
                    .tooltip("snap clips to edges, playhead and markers")
                .xsmall()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.snapping_enabled = !this.snapping_enabled;
                    cx.notify();
                })),
        );
        toggle_row = toggle_row.child(
            Button::new("set-toggle-guides")
                .label(format!(
                    "guides: {}",
                    match guides {
                        0 => "off",
                        1 => "thirds",
                        2 => "thirds+center",
                        _ => "safe zones",
                    }
                ))
                .tooltip("composition guides over the preview")
                .xsmall()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.guide_mode = (this.guide_mode + 1) % 4;
                    cx.notify();
                })),
        );
        panel = panel.child(toggle_row);
        panel = panel.child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Canvas and cover changes are undoable. Click outside to close."),
        );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(0.0, 0.0, 0.0, 0.58))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_settings = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px((self.window_width - 48.0).clamp(320.0, 720.0)))
                    .max_w(px((self.window_width - 48.0).clamp(320.0, 720.0)))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(px(18.0))
                    .shadow_lg()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .child(panel),
            )
            .into_any_element()
    }

    fn render_export_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        if !self.show_export {
            return div().into_any_element();
        }
        let modal_width = (self.window_width - 48.0).clamp(320.0, 680.0);
        let timeline_empty = self.project().tracks.iter().all(|track| track.clips.is_empty());
        let mut panel = v_flex().gap_4().p_5().w(px(modal_width));
        panel = panel.child(
            h_flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(38.0))
                        .h(px(38.0))
                        .rounded(px(12.0))
                        .bg(theme.accent.opacity(0.22))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(KitIconName::MonitorUp),
                )
                .child(
                    v_flex()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_lg()
                                .font_weight(gpui::FontWeight::BOLD)
                                .child("Export project"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!(
                                    "{} × {} at {:.0} fps · {:.1}s timeline",
                                    self.project().canvas.width,
                                    self.project().canvas.height,
                                    self.project().frame_rate,
                                    self.project().duration(),
                                )),
                        ),
                ),
        );

        let mut formats = h_flex().gap_1().items_center().flex_wrap().child(
            div()
                .w(px(112.0))
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("format"),
        );
        for format in ["mp4", "webm", "gif", "mov", "mp3", "wav", "png"] {
            let current = self.export_format == format;
            formats = formats.child(
                Button::new(format!("export-format-{format}"))
                    .label(format)
                    .xsmall()
                    .when(current, |button| button.primary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.export_format = format.into();
                        cx.notify();
                    })),
            );
        }
        panel = panel.child(formats);

        let audio_output = matches!(self.export_format.as_str(), "mp3" | "wav");
        let still_output = self.export_format == "png";
        let show_quality = !still_output && self.export_format != "wav";
        let show_video_options = !audio_output && !still_output;
        let show_range = !still_output;
        let show_volume = !still_output && self.export_format != "gif";
        let show_stream_copy = matches!(self.export_format.as_str(), "mp4" | "mov" | "webm");

        let mut quality = h_flex().gap_1().items_center().flex_wrap().child(
            div()
                .w(px(112.0))
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("quality"),
        );
        for (index, label) in ["draft", "standard", "high"].iter().enumerate() {
            let current = self.export_quality == index;
            quality = quality.child(
                Button::new(format!("export-quality-{index}"))
                    .label(*label)
                    .xsmall()
                    .when(current, |button| button.primary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.export_quality = index;
                        cx.notify();
                    })),
            );
        }
        if show_quality {
            panel = panel.child(quality);
        }

        let mut resolution = h_flex().gap_1().items_center().flex_wrap().child(
            div()
                .w(px(112.0))
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("resolution"),
        );
        for (index, label) in ["original", "1080p", "720p", "480p"].iter().enumerate() {
            let current = self.export_size == index;
            resolution = resolution.child(
                Button::new(format!("export-size-{index}"))
                    .label(*label)
                    .xsmall()
                    .when(current, |button| button.primary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.export_size = index;
                        cx.notify();
                    })),
            );
        }
        if show_video_options {
            panel = panel.child(resolution);
        }

        let mut platform = h_flex().gap_1().items_center().flex_wrap().child(
            div()
                .w(px(112.0))
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("platform"),
        );
        for (index, label) in ["custom", "youtube", "tiktok", "x", "archive"].iter().enumerate() {
            let current = self.export_platform == index;
            platform = platform.child(
                Button::new(format!("export-platform-{index}"))
                    .label(*label)
                    .xsmall()
                    .when(current, |button| button.primary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.export_platform = index;
                        cx.notify();
                    })),
            );
        }
        if show_video_options {
            panel = panel.child(platform);
        }

        let range_label = match (self.export_in, self.export_out) {
            (Some(start), Some(end)) => format!("range {:.2}s → {:.2}s", start, end),
            (Some(start), None) => format!("range {:.2}s → end", start),
            _ => "range full timeline".into(),
        };
        if show_range {
            panel = panel.child(
            h_flex()
                .gap_1()
                .items_center()
                .flex_wrap()
                .child(
                    div()
                        .w(px(112.0))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(range_label),
                )
                .child(
                    Button::new("export-set-in")
                        .label("set in")
                        .tooltip("use the playhead as export start (i)")
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.export_in = Some(this.playhead);
                            if let Some(out) = this.export_out && out < this.playhead {
                                this.export_out = None;
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("export-set-out")
                        .label("set out")
                        .tooltip("use the playhead as export end (o)")
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.export_in.is_some_and(|start| this.playhead <= start) {
                                this.status = "export out must be after export in".into();
                            } else {
                                this.export_out = Some(this.playhead);
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("export-clear-range")
                        .label("clear")
                        .tooltip("export the full timeline (shift-x)")
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.export_in = None;
                            this.export_out = None;
                            cx.notify();
                        })),
                ),
        );
        }

        let volume_pct = (self.project().master_volume * 100.0).round() as i32;
        if show_stream_copy || show_volume {
            panel = panel.child(
            h_flex()
                .gap_1()
                .items_center()
                .flex_wrap()
                .child(
                    div()
                        .w(px(112.0))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("output"),
                )
                .when(show_stream_copy, |row| {
                    row.child(
                    Button::new("export-stream-copy")
                        .label(if self.export_stream_copy { "passthrough" } else { "re-encode" })
                        .tooltip("passthrough copies one untouched source stream when possible")
                        .xsmall()
                        .when(self.export_stream_copy, |button| button.primary())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.export_stream_copy = !this.export_stream_copy;
                            cx.notify();
                        })),
                )
                })
                .when(show_volume, |row| {
                    row.child(
                    Button::new("master-volume")
                        .label(format!("volume {volume_pct}%"))
                        .tooltip("master volume — click to cycle monitoring and mixdown level")
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            let current = this.project().master_volume;
                            let next = if current > 0.9 {
                                0.75
                            } else if current > 0.6 {
                                0.5
                            } else if current > 0.3 {
                                0.25
                            } else {
                                1.0
                            };
                            this.execute(Command::SetMasterVolume { volume: next }, cx);
                        })),
                    )
                }),
        );
        }

        if timeline_empty {
            panel = panel.child(
                div()
                    .rounded(px(10.0))
                    .bg(theme.secondary.opacity(0.72))
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("The timeline is empty. Import media or add a title before exporting."),
            );
        }

        panel = panel.child(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().flex_1())
                .child(
                    Button::new("export-cancel")
                        .label("Close")
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_export = false;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("export-start")
                        .icon(KitIconName::MonitorUp)
                        .label(if self.export_progress.is_some() {
                            "Exporting…"
                        } else if timeline_empty {
                            "Nothing to export"
                        } else {
                            "Choose file and export"
                        })
                        .primary()
                        .disabled(self.export_progress.is_some() || timeline_empty)
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_export = false;
                            this.export_project(cx);
                        })),
                ),
        );

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(0.0, 0.0, 0.0, 0.58))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_export = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(px(18.0))
                    .shadow_lg()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .child(panel),
            )
            .into_any_element()
    }

    fn render_help_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        if !self.show_help {
            return div().into_any_element();
        }
        let sections: Vec<(&str, Vec<(&str, &str)>)> = vec![
            ("playback", vec![
                ("space", "play / pause"),
                ("j k l", "shuttle reverse / pause / forward"),
                ("left right", "step one frame"),
                ("home end", "jump to start / end"),
                ("up down", "previous / next edit point"),
                ("ctrl+l", "loop playback"),
            ]),
            ("editing", vec![
                ("s", "split at playhead"),
                ("q w", "ripple-trim to playhead"),
                ("ctrl+c/v", "copy / paste clip"),
                ("ctrl+d", "duplicate clip"),
                ("delete", "delete clip"),
                ("shift+backspace", "ripple delete"),
                ("ctrl+arrows", "nudge clip one frame"),
                ("alt+arrows", "slip clip content"),
                ("n", "toggle snapping"),
                ("ctrl+z", "undo"),
                ("ctrl+shift+z", "redo"),
            ]),
            ("timeline", vec![
                ("i o shift+x", "export in/out/clear"),
                ("m ctrl+m", "add / jump to marker"),
                ("ctrl+-/=", "zoom timeline"),
                ("ctrl+0", "zoom to fit"),
                ("ctrl+b", "compare original vs graded"),
                ("1-9", "multicam cut to angle"),
                ("ctrl+a", "select all clips"),
            ]),
            ("file", vec![
                ("ctrl+s", "save project"),
                ("ctrl+o", "open project"),
            ]),
            ("mouse", vec![
                ("drag clip", "move selected clips"),
                ("drag empty area", "marquee-select clips"),
                ("drag clip edge", "trim in/out"),
                ("hover timeline", "skim preview"),
                ("drag in preview", "move clip transform"),
                ("ctrl+wheel", "zoom timeline"),
                ("wheel", "scroll timeline horizontally"),
                ("right-click clip", "context menu"),
                ("double-click compound", "edit nested project"),
            ]),
        ];
        let modal_width = (self.window_width - 48.0).clamp(360.0, 900.0);
        let modal_max_height = (self.window_height - 48.0).clamp(360.0, 740.0);
        // GPUI only creates a scroll range when the scroll container itself is
        // height-constrained. Estimate the wrapped shortcut columns well enough
        // to give the dialog a natural height on large windows and a definite
        // compact height when the content no longer fits.
        let min_column_width = 255.0;
        let column_gap = 20.0;
        let inner_width = modal_width - 40.0;
        let columns_per_row = ((inner_width + column_gap) / (min_column_width + column_gap))
            .floor()
            .max(1.0) as usize;
        let column_width =
            (inner_width - column_gap * (columns_per_row - 1) as f32) / columns_per_row as f32;
        let entry_counts: Vec<usize> = sections
            .iter()
            .map(|(_, entries)| entries.len())
            .collect();
        let mut rows_height = 0.0f32;
        let mut row_count = 0usize;
        for row in entry_counts.chunks(columns_per_row) {
            rows_height += row
                .iter()
                .map(|count| 42.0 + *count as f32 * 25.0)
                .fold(0.0f32, f32::max);
            row_count += 1;
        }
        if row_count > 1 {
            rows_height += (row_count - 1) as f32 * 16.0;
        }
        let desired_height = 40.0 + 52.0 + 32.0 + rows_height + 20.0;
        let modal_height = desired_height.min(modal_max_height);
        let mut panel = v_flex()
            .id("help-panel")
            .gap_4()
            .p_5()
            .h_full()
            .overflow_y_scroll();
        panel = panel.child(
            h_flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(38.0))
                        .h(px(38.0))
                        .rounded(px(12.0))
                        .bg(theme.accent.opacity(0.20))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(KitIconName::CircleQuestionMark),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .child(
                            div()
                                .text_lg()
                                .font_weight(gpui::FontWeight::BOLD)
                                .child("Keyboard shortcuts"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Editing, playback, timeline and mouse workflow"),
                        ),
                )
                .child(
                    Button::new("help-close")
                        .icon(KitIconName::X)
                        .tooltip("close help")
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_help = false;
                            cx.notify();
                        })),
                ),
        );
        let mut columns = h_flex().gap_5().items_start().flex_wrap();
        for (title, entries) in sections {
            let mut col = v_flex().w(px(column_width)).gap_1().p_3().rounded(px(12.0)).bg(theme.secondary.opacity(0.52)).border_1().border_color(theme.border.opacity(0.55));
            col = col.child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child(title),
            );
            for (key, desc) in entries {
                col = col.child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .w(px(104.0))
                                .px(px(5.0))
                                .py(px(2.0))
                                .rounded(px(6.0))
                                .bg(theme.background)
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme.ring)
                                .child(key),
                        )
                        .child(div().flex_1().min_w(px(0.0)).text_xs().child(desc)),
                );
            }
            columns = columns.child(col);
        }
        panel = panel.child(columns);
        panel = panel.child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Press ? or Escape to close."),
        );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(0.0, 0.0, 0.0, 0.58))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_help = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(modal_width))
                    .max_w(px(modal_width))
                    .h(px(modal_height))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(px(18.0))
                    .shadow_lg()
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .child(panel),
            )
            .into_any_element()
    }

    fn render_context_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let popover_bg = theme.popover;
        let border_c = theme.border;
        if let Some((mx, my, clip_id)) = self.context_menu.clone() {
            let items: Vec<(&str, &str, KitIconName)> = vec![
                ("split", "split at playhead", KitIconName::Scissors),
                ("copy", "copy", KitIconName::Copy),
                ("paste", "paste at playhead", KitIconName::ClipboardPaste),
                ("duplicate", "duplicate", KitIconName::CopyPlus),
                ("delete", "delete", KitIconName::Trash),
                ("ripple", "ripple delete", KitIconName::FoldHorizontal),
                ("reverse", "reverse", KitIconName::Undo2),
                ("enable", "enable/disable", KitIconName::Eye),
            ];
            let mut menu_col = v_flex().gap_1().p_1();
            for (action, label, icon) in items {
                let clip_id_a = clip_id.clone();
                menu_col = menu_col.child(
                    Button::new(format!("ctx-{}", action))
                        .icon(icon)
                        .label(label)
                        .small()
                        .ghost()
                        .w_full()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let clip_id = clip_id_a.clone();
                            match action {
                                "split" => this.split_at_playhead(cx),
                                "copy" => this.copy_selection(),
                                "paste" => this.paste_at_playhead(cx),
                                "duplicate" => this.duplicate_selected(cx),
                                "delete" => {
                                    // editor convention: when the clicked clip is
                                    // part of a multi-selection, the operation
                                    // applies to the whole selection
                                    let targets: Vec<String> =
                                        if this.multi_selection.len() > 1
                                            && this.multi_selection.iter().any(|id| id == &clip_id)
                                        {
                                            this.multi_selection.clone()
                                        } else {
                                            vec![clip_id]
                                        };
                                    this.execute(
                                        Command::Batch {
                                            commands: targets
                                                .into_iter()
                                                .map(|clip_id| Command::RemoveClip { clip_id })
                                                .collect(),
                                        },
                                        cx,
                                    )
                                }
                                "ripple" => {
                                    this.execute(Command::RippleDeleteClip { clip_id }, cx)
                                }
                                "reverse" => {
                                    if let Some((_, clip)) = this
                                        .project()
                                        .find_clip(&clip_id)
                                        .map(|(t, c)| (t.clone(), c.clone()))
                                    {
                                        this.execute(
                                            Command::SetReverse {
                                                clip_id,
                                                reverse: !clip.reverse,
                                            },
                                            cx,
                                        );
                                    }
                                }
                                "enable" => {
                                    if let Some((_, clip)) = this
                                        .project()
                                        .find_clip(&clip_id)
                                        .map(|(t, c)| (t.clone(), c.clone()))
                                    {
                                        this.execute(
                                            Command::SetClipEnabled {
                                                clip_id,
                                                enabled: !clip.enabled,
                                            },
                                            cx,
                                        );
                                    }
                                }
                                _ => {}
                            }
                            this.context_menu = None;
                            cx.notify();
                        })),
                );
            }
            let menu_x = mx.min((self.window_width - 204.0).max(8.0));
            let menu_y = my.min((self.window_height - 286.0).max(8.0));
            div()
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(menu_x))
                        .top(px(menu_y))
                        .w(px(190.0))
                        .bg(popover_bg)
                        .border_1()
                        .border_color(border_c)
                        .rounded(px(12.0))
                        .shadow_lg()
                        .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
                        .child(menu_col),
                )
        } else {
            div().w(px(0.0)).h(px(0.0)).invisible()
        }
    }

    fn render_track_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        if let Some((mx, my, track_id)) = self.track_menu.clone() {
            let items: Vec<(&str, &str, KitIconName)> = vec![
                ("solo", "solo track", KitIconName::Headphones),
                ("duck", "cycle ducking", KitIconName::AudioLines),
                ("up", "move track up", KitIconName::ChevronUp),
                ("down", "move track down", KitIconName::ChevronDown),
                ("duplicate", "duplicate track", KitIconName::CopyPlus),
            ];
            let mut menu_col = v_flex().gap_1().p_1();
            for (action, label, icon) in items {
                let track_id_a = track_id.clone();
                menu_col = menu_col.child(
                    Button::new(format!("track-menu-{}", action))
                        .icon(icon)
                        .label(label)
                        .small()
                        .ghost()
                        .w_full()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let track_id = track_id_a.clone();
                            match action {
                                "solo" => {
                                    let current = this
                                        .project()
                                        .tracks
                                        .iter()
                                        .find(|t| t.id == track_id)
                                        .map(|t| t.solo)
                                        .unwrap_or(false);
                                    this.execute(
                                        Command::SetTrackSolo {
                                            track_id,
                                            solo: !current,
                                        },
                                        cx,
                                    );
                                }
                                "duck" => {
                                    let current = this
                                        .project()
                                        .tracks
                                        .iter()
                                        .find(|t| t.id == track_id)
                                        .map(|t| t.ducking)
                                        .unwrap_or(0.0);
                                    let next = if current < 0.15 {
                                        0.3
                                    } else if current < 0.4 {
                                        0.5
                                    } else if current < 0.7 {
                                        0.8
                                    } else {
                                        0.0
                                    };
                                    this.execute(
                                        Command::SetTrackDucking {
                                            track_id,
                                            amount: next,
                                        },
                                        cx,
                                    );
                                }
                                "up" | "down" => {
                                    let pos = this
                                        .project()
                                        .tracks
                                        .iter()
                                        .position(|t| t.id == track_id)
                                        .unwrap_or(0);
                                    let len = this.project().tracks.len();
                                    let new_index = if action == "up" {
                                        pos.saturating_sub(1)
                                    } else {
                                        (pos + 1).min(len.saturating_sub(1))
                                    };
                                    if new_index != pos {
                                        this.execute(
                                            Command::MoveTrack {
                                                track_id,
                                                new_index,
                                            },
                                            cx,
                                        );
                                    }
                                }
                                "duplicate" => {
                                    this.execute(
                                        Command::DuplicateTrack {
                                            track_id,
                                            new_track_id: format!("track-{}", uuid_like()),
                                        },
                                        cx,
                                    );
                                    this.status = "track duplicated".into();
                                }
                                _ => {}
                            }
                            this.track_menu = None;
                            cx.notify();
                        })),
                );
            }
            let menu_x = mx.min((self.window_width - 204.0).max(8.0));
            let menu_y = my.min((self.window_height - 208.0).max(8.0));
            div()
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.track_menu = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(menu_x))
                        .top(px(menu_y))
                        .w(px(188.0))
                        .bg(theme.popover)
                        .border_1()
                        .border_color(theme.border)
                        .rounded(px(12.0))
                        .shadow_lg()
                        .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
                        .child(menu_col),
                )
        } else {
            div().w(px(0.0)).h(px(0.0)).invisible()
        }
    }

    fn title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let compact = self.window_width < 900.0;
        let project_name = self.project().name.clone();
        let dirty = self.dirty_since.is_some();
        h_flex()
            .w_full()
            .h(px(52.0))
            .px_3()
            .gap_2()
            .items_center()
            .bg(theme.title_bar)
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_none()
                    .child(
                        img("cut-logo.png")
                            .w(px(30.0))
                            .h(px(30.0))
                            .rounded(px(9.0)),
                    )
                    .child(
                        v_flex()
                            .gap(px(0.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Cut"),
                            )
                            .when(!compact, |col| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(if dirty {
                                            format!("{} · edited", project_name)
                                        } else {
                                            project_name.clone()
                                        }),
                                )
                            }),
                    ),
            )
            .child(div().w(px(1.0)).h(px(24.0)).bg(theme.border))
            .child(
                Button::new("new-project")
                    .icon(KitIconName::FilePlus)
                    .when(!compact, |button| button.label("New"))
                    .tooltip("new project")
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.new_project(cx);
                    })),
            )
            .child(
                Button::new("open-project")
                    .icon(KitIconName::FolderOpen)
                    .when(!compact, |button| button.label("Open"))
                    .tooltip("open project (ctrl-o)")
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_project_dialog(window, cx);
                    })),
            )
            .child(
                Button::new("save")
                    .icon(KitIconName::Save)
                    .when(!compact, |button| button.label("Save"))
                    .tooltip("save project (ctrl-s)")
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.save_project(cx);
                    })),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .px_1()
                    .py_1()
                    .rounded(px(12.0))
                    .bg(theme.secondary)
                    .child(
                        Button::new("undo")
                            .icon(IconName::Undo)
                            .tooltip("undo (ctrl-z)")
                            .small()
                            .ghost()
                            .disabled(!self.engine.can_undo())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.engine.undo() {
                                    this.preview_at = -1.0;
                                    this.preview_cache.clear();
                                    this.render_generation += 1;
                                    this.preview_cache_order.clear();
                                    this.render_preview_frame(cx);
                                    this.status = "undo".into();
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("redo")
                            .icon(IconName::Redo)
                            .tooltip("redo (ctrl-shift-z)")
                            .small()
                            .ghost()
                            .disabled(!self.engine.can_redo())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.engine.redo() {
                                    this.preview_at = -1.0;
                                    this.preview_cache.clear();
                                    this.render_generation += 1;
                                    this.preview_cache_order.clear();
                                    this.render_preview_frame(cx);
                                    this.status = "redo".into();
                                }
                                cx.notify();
                            })),
                    ),
            )

            .child(
                Button::new("open-help")
                    .icon(KitIconName::CircleQuestionMark)
                    .tooltip("keyboard shortcuts and mouse reference (?)")
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_help = !this.show_help;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("open-settings")
                    .icon(KitIconName::Settings)
                    .tooltip("project settings")
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_settings = !this.show_settings;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("export")
                    .icon(KitIconName::MonitorUp)
                    .label("Export")
                    .tooltip("choose export settings and render the movie")
                    .primary()
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_export = true;
                        cx.notify();
                    })),
            )
    }

    fn export_cover_image(&mut self, cx: &mut Context<Self>) {
        let project = self.project().clone();
        let time = project.cover_time.unwrap_or(0.0);
        let directory = self
            .project_path
            .as_ref()
            .and_then(|path| path.parent().map(|parent| parent.to_path_buf()))
            .unwrap_or_else(std::env::temp_dir);
        let prompt = cx.prompt_for_new_path(&directory, Some("cut-cover.png"));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = prompt.await {
                let result = smol::unblock(move || {
                    let ppm = render_preview_ppm(&project, time, &ExportConfig::default())
                        .map_err(|error| format!("cover render failed: {error}"))?;
                    let image = image::load_from_memory_with_format(&ppm, image::ImageFormat::Pnm)
                        .map_err(|error| format!("cover decode failed: {error}"))?;
                    let mut png = std::io::Cursor::new(Vec::new());
                    image
                        .write_to(&mut png, image::ImageFormat::Png)
                        .map_err(|error| format!("cover encode failed: {error}"))?;
                    std::fs::write(&path, png.into_inner())
                        .map_err(|error| format!("cover write failed: {error}"))?;
                    Ok::<_, String>(path)
                })
                .await;
                this.update(cx, |this, cx| {
                    this.status = match result {
                        Ok(path) => format!("cover exported to {}", path.display()).into(),
                        Err(error) => format!("cover export failed: {error}").into(),
                    };
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    fn import_media(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import media".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                this.update(cx, |this, cx| {
                    for path in paths {
                        this.import_to_pool(&path, cx);
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    fn relink_offline_clip(&mut self, clip_id: &str, cx: &mut Context<Self>) {
        // offline-media workflow: pick the file the missing clip should
        // point at — every clip referencing the old path relinks at once,
        // like CapCut/iMovie media relinking
        let Some((_, clip)) = self.project().find_clip(clip_id).map(|(t, c)| (t.clone(), c.clone())) else {
            return;
        };
        let old_path = clip.asset.path.clone();
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(format!("Relink: {}", old_path).into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(new_path) = paths.first()
            {
                let new_string = new_path.to_string_lossy().to_string();
                this.update(cx, |this, cx| {
                    this.execute(
                        Command::RelinkAsset {
                            old_path: old_path.clone(),
                            new_path: new_string.clone(),
                        },
                        cx,
                    );
                    this.offline_media.remove(&old_path);
                    this.status = format!("relinked to {}", new_string).into();
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    fn import_captions(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import captions (.srt/.vtt/.ass)".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                this.update(cx, |this, cx| {
                    if let Some(path) = paths.first() {
                        this.add_caption_track(path, cx);
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    fn add_caption_track(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let Ok(content) = std::fs::read_to_string(path) else {
            self.status = "cannot read captions file".into();
            cx.notify();
            return;
        };
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default();
        let captions = if ext == "vtt" {
            rustcut::captions::parse_vtt(&content)
        } else if ext == "ass" || ext == "ssa" {
            rustcut::captions::parse_ass(&content)
        } else {
            rustcut::captions::parse_srt(&content)
        };
        if captions.is_empty() {
            self.status = "no captions found in file".into();
            cx.notify();
            return;
        }
        let count = captions.len();
        self.add_captions(captions, 0.0, cx);
        self.status = format!("imported {} captions", count).into();
        cx.notify();
    }

    fn export_captions(&mut self, cx: &mut Context<Self>) {
        let project = self.project().clone();
        let has_captions = project.tracks.iter().any(|track| {
            track.kind == rustcut::model::TrackKind::Text
                && track.clips.iter().any(|clip| clip.text_content.is_some())
        });
        if !has_captions {
            self.status = "no text captions to export".into();
            cx.notify();
            return;
        }
        let directory = self
            .project_path
            .as_ref()
            .and_then(|path| path.parent().map(|parent| parent.to_path_buf()))
            .unwrap_or_else(std::env::temp_dir);
        let prompt = cx.prompt_for_new_path(&directory, Some("captions.srt"));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = prompt.await {
                let mut captions: Vec<rustcut::captions::Caption> = project
                    .tracks
                    .iter()
                    .filter(|track| track.kind == rustcut::model::TrackKind::Text)
                    .flat_map(|track| track.clips.iter())
                    .filter_map(|clip| {
                        clip.text_content.as_ref().map(|text| rustcut::captions::Caption {
                            start: clip.timeline_start,
                            end: clip.end(),
                            text: text.clone(),
                        })
                    })
                    .collect();
                captions.sort_by(|left, right| left.start.total_cmp(&right.start));
                let result = if captions.is_empty() {
                    Err("no text captions to export".to_string())
                } else {
                    let extension = path
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let contents = match extension.as_str() {
                        "vtt" => rustcut::captions::write_vtt(&captions),
                        "ass" | "ssa" => rustcut::captions::write_ass(&captions),
                        _ => rustcut::captions::write_srt(&captions),
                    };
                    std::fs::write(&path, contents)
                        .map(|_| captions.len())
                        .map_err(|error| format!("caption export failed: {error}"))
                };
                this.update(cx, |this, cx| {
                    this.status = match result {
                        Ok(count) => format!("exported {count} captions").into(),
                        Err(error) => error.into(),
                    };
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    // shared caption-clip creation for the import dialog and transcription:
    // captions are placed on a fresh text track in the lower third, shifted
    // by `time_offset` (zero for file import, the clip start for per-clip
    // transcription), with overlaps resolved for a single non-overlapping caption track
    fn add_captions(
        &mut self,
        captions: Vec<rustcut::captions::Caption>,
        time_offset: f64,
        cx: &mut Context<Self>,
    ) {
        // one atomic undo step for the whole caption batch: a transcription
        // or srt import producing 40 clips must not take 40 undos to revert
        let count = self.project().tracks.len();
        let track = rustcut::model::Track {
            id: format!("track-{}", uuid_like()),
            name: format!("text {}", count + 1),
            kind: rustcut::model::TrackKind::Text,
            muted: false,
            visible: true,
            solo: false,
            locked: false,
            volume: 1.0,
            volume_keyframes: Vec::new(),
            ducking: 0.0,
            height: 42.0,
            clips: Vec::new(),
        };
        let track_id = track.id.clone();
        let mut commands = vec![Command::AddTrack { track, index: None }];
        // captions belong in the lower third (NLE convention), not dead-center
        let caption_y = (self.project().canvas.height as f64) * 0.33;
        // real-world srt files overlap constantly; clips cannot overlap on a
        // track, so the shared importer normalization clips overlapped starts
        // deterministically instead of rejecting the whole caption batch
        let mut captions = captions;
        rustcut::captions::normalize_overlaps(&mut captions);
        for caption in captions {
            let mut clip = rustcut::model::Clip::new_text(
                format!("cap-{}", uuid_simple()),
                caption.text,
                caption.start + time_offset,
                // no minimum-duration clamping here: word-by-word captions
                // are often 0.1-0.2s, and stretching them past the next
                // caption's start overlaps the track and the whole batch
                // gets rejected by validation (measured: words mode added
                // zero clips before this fix)
                caption.end - caption.start,
            );
            // the short-form caption look: a quick scale pop-in at the head
            // of every caption, as ordinary editable keyframes
            let pop = 0.12_f64.min(clip.duration / 3.0);
            if pop > 0.02 {
                use rustcut::model::{Easing, Keyframe, KeyframeTrack};
                for axis in ["transform.scale_x", "transform.scale_y"] {
                    clip.keyframes.push(KeyframeTrack {
                        property: axis.into(),
                        points: vec![
                            Keyframe {
                                time: 0.0,
                                value: 0.8,
                                easing: Easing::Linear,
                                bezier: None,
                            },
                            Keyframe {
                                time: pop,
                                value: 1.0,
                                easing: Easing::EaseOut,
                                bezier: None,
                            },
                        ],
                    });
                }
            }
            clip.transform.y = caption_y;
            let mut style = clip.text_style.clone().unwrap_or_default();
            style.font_size = 42.0;
            clip.text_style = Some(style);
            commands.push(Command::AddClip {
                track_id: track_id.clone(),
                clip,
            });
        }
        self.execute(Command::Batch { commands }, cx);
    }

    // auto-captions, OpenCut/CapCut-style: extract the clip's used audio
    // range, transcribe it with faster-whisper (scripts/transcribe.py) in
    // the background, then drop the segments as caption clips offset to the
    // clip's position on the timeline
    fn transcribe_clip(&mut self, clip_id: &str, cx: &mut Context<Self>) {
        self.transcribe_clip_mode(clip_id, false, cx);
    }

    fn transcribe_clip_mode(&mut self, clip_id: &str, word_mode: bool, cx: &mut Context<Self>) {
        let Some((_, clip)) = self.project().find_clip(clip_id).map(|(t, c)| (t.clone(), c.clone())) else {
            return;
        };
        if !matches!(
            clip.asset.media_type,
            rustcut::model::AssetType::Video | rustcut::model::AssetType::Audio
        ) {
            self.status = "transcribe needs audio or video media".into();
            cx.notify();
            return;
        }
        if self.transcribing {
            self.status = "transcription already running".into();
            cx.notify();
            return;
        }
        // speech-to-text times words in source media time; for speed-
        // changed or reversed clips those timings would land wrong on the
        // timeline, so refuse clearly instead of misplacing every caption
        if clip.reverse || (clip.speed - 1.0).abs() > 0.001 {
            self.status = "transcribe needs speed 1x, non-reversed clips".into();
            cx.notify();
            return;
        }
        self.transcribing = true;
        self.status = "transcribing…".into();
        cx.notify();
        let path = clip.asset.path.clone();
        let source_in = clip.source_in;
        let duration = clip.duration * clip.speed.max(0.01);
        let timeline_start = clip.timeline_start;
        cx.spawn(async move |this, cx| {
            let captions = cx
                .background_executor()
                .spawn(async move {
                    let id = uuid_simple();
                    let wav = format!("/tmp/rustcut-transcribe-{id}.wav");
                    let srt = format!("/tmp/rustcut-transcribe-{id}.srt");
                    let extract = std::process::Command::new("ffmpeg")
                        .args([
                            "-y", "-v", "error",
                            "-ss", &format!("{source_in}"),
                            "-i", &path,
                            "-t", &format!("{duration}"),
                            "-vn", "-ac", "1", "-ar", "16000",
                            &wav,
                        ])
                        .output()
                        .ok()?;
                    if !extract.status.success() {
                        return None;
                    }
                    let script = std::env::var("RUSTCUT_TRANSCRIBE")
                        .unwrap_or_else(|_| "scripts/transcribe.py".into());
                    let mode = if word_mode { "words" } else { "chunks" };
                    let run = std::process::Command::new("python3")
                        .args([&script, &wav, &srt, "tiny", mode])
                        .output()
                        .ok()?;
                    let _ = std::fs::remove_file(&wav);
                    if !run.status.success() {
                        return None;
                    }
                    let contents = std::fs::read_to_string(&srt).ok()?;
                    let _ = std::fs::remove_file(&srt);
                    let captions = rustcut::captions::parse_srt(&contents);
                    if captions.is_empty() {
                        None
                    } else {
                        Some(captions)
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                this.transcribing = false;
                match captions {
                    Some(captions) => {
                        let count = captions.len();
                        this.add_captions(captions, timeline_start, cx);
                        this.status = format!("transcribed {} captions", count).into();
                    }
                    None => {
                        this.status = "transcription found no speech".into();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }


    fn tts_clip(&mut self, clip_id: &str, cx: &mut Context<Self>) {
        // CapCut-style text-to-speech: synthesize the text clip's content
        // with ffmpeg flite and drop it on an audio track aligned to the
        // text clip, so captions can be narrated in one click
        let Some((_, clip)) = self.project().find_clip(clip_id).map(|(t, c)| (t.clone(), c.clone())) else {
            return;
        };
        let Some(text) = clip.text_content.clone().filter(|t| !t.trim().is_empty()) else {
            self.status = "tts needs a text clip with content".into();
            cx.notify();
            return;
        };
        let timeline_start = clip.timeline_start;
        // persist next to the project file when there is one — /tmp wipes
        // between reboots and the audio must reload with the project
        let dir = self
            .project_path
            .as_ref()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(std::env::temp_dir);
        let id = uuid_simple();
        let wav = dir.join(format!("tts-{id}.wav"));
        let wav_string = wav.to_string_lossy().to_string();
        let wav_for_ui = wav_string.clone();
        self.status = "synthesizing speech…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let ok = cx
                .background_executor()
                .spawn(async move {
                    // write text to a file: flite's text= option breaks on
                    // quotes/spaces in filtergraph escaping, textfile is robust
                    let txt = format!("/tmp/rustcut-tts-{id}.txt");
                    if std::fs::write(&txt, &text).is_err() {
                        return false;
                    }
                    let run = std::process::Command::new("ffmpeg")
                        .args([
                            "-y", "-v", "error",
                            "-f", "lavfi",
                            "-i", &format!("flite=textfile={txt}:voice=slt"),
                            "-ar", "44100",
                            &wav_string,
                        ])
                        .output();
                    let _ = std::fs::remove_file(&txt);
                    run.map(|o| o.status.success()).unwrap_or(false)
                        && std::path::Path::new(&wav_string).exists()
                })
                .await;
            this.update(cx, |this, cx| {
                if ok {
                    this.playhead = timeline_start;
                    this.add_media_at_playhead(&wav_for_ui, rustcut::model::AssetType::Audio, cx);
                    this.status = format!("speech synthesized ({})", wav_for_ui).into();
                } else {
                    this.status = "tts synthesis failed (flite voice missing?)".into();
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn expand_selection_with_groups(&mut self) {
        // clicking any member of a clip group selects the whole group —
        // the CapCut/Premiere grouping behavior multicam already relies on
        let project = self.project().clone();
        let mut group_ids: Vec<String> = self
            .multi_selection
            .iter()
            .filter_map(|id| project.find_clip(id).and_then(|(_, c)| c.group_id.clone()))
            .collect();
        group_ids.sort();
        group_ids.dedup();
        if group_ids.is_empty() {
            return;
        }
        let mut additions = Vec::new();
        for track in &project.tracks {
            for clip in &track.clips {
                if let Some(group) = &clip.group_id
                    && group_ids.contains(group) && !self.multi_selection.contains(&clip.id) {
                        additions.push(clip.id.clone());
                    }
            }
        }
        self.multi_selection.extend(additions);
    }

    fn compound_selected_clips(&mut self, cx: &mut Context<Self>) {
        // nest the selected clips into a compound clip: the selection is
        // written to a standalone project file next to the current project
        // and replaced by one clip referencing it — the export pipeline
        // pre-renders nested projects recursively (prepare_compound_clips)
        let ids: Vec<String> = if self.multi_selection.len() > 1 {
            self.multi_selection.clone()
        } else {
            match self.selected_clip.clone() {
                Some(id) => vec![id],
                None => return,
            }
        };
        let project = self.project().clone();
        let mut selected = Vec::new();
        for id in &ids {
            if let Some((track, clip)) = project.find_clip(id) {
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
        let primary_id = selected[0].1.id.clone();
        let directory = self
            .project_path
            .as_ref()
            .and_then(|path| path.parent().map(|parent| parent.to_path_buf()))
            .unwrap_or_else(std::env::temp_dir);
        let suggested = format!("{primary_id}.compound.json");
        let prompt = cx.prompt_for_new_path(&directory, Some(&suggested));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = prompt.await {
                this.update(cx, |this, cx| {
                    this.compound_to_path(&selected, &project, first_start, span, &path, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn compound_to_path(
        &mut self,
        selected: &[(rustcut::model::Track, rustcut::model::Clip)],
        project: &rustcut::model::Project,
        first_start: f64,
        span: f64,
        path: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        let primary_id = selected[0].1.id.clone();
        let _ = primary_id;
        {
                    let mut nested_project = rustcut::model::Project::new(
                        format!("{primary_id}-compound"),
                        format!("{} compound", selected[0].1.name),
                        project.canvas.width,
                        project.canvas.height,
                        project.frame_rate,
                    );
                    nested_project.canvas.background = project.canvas.background.clone();
                    for (track, clip) in selected.iter() {
                        let nested_track_id = format!("nested-{}", track.id);
                        if !nested_project
                            .tracks
                            .iter()
                            .any(|nested_track| nested_track.id == nested_track_id)
                        {
                            nested_project.tracks.push(rustcut::model::Track {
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
                        // a transition handle that pointed at a clip left
                        // outside the compound dangles and makes the nested
                        // project fail validation — keep transitions only
                        // when the adjacent follower came along
                        if nested_clip.transition_out.is_some() {
                            let end = clip.end();
                            let follower_selected = selected.iter().any(|(t, c)| {
                                t.id == track.id
                                    && c.id != clip.id
                                    && (c.timeline_start - end).abs() < 0.000_001
                            });
                            if !follower_selected {
                                nested_clip.transition_out = None;
                            }
                        }
                        if let Some(nested_track) = nested_project
                            .tracks
                            .iter_mut()
                            .find(|nested_track| nested_track.id == nested_track_id)
                        {
                            nested_track.clips.push(nested_clip);
                        }
                    }
                    if let Err(error) = nested_project.save_json(path) {
                        self.status = format!("compound save failed: {error}").into();
                        cx.notify();
                        return;
                    }
                    let (first_track, first_clip) = &selected[0];
                    let mut outer = first_clip.clone();
                    outer.id = format!("compound-{}", uuid_like());
                    outer.asset.path = path.to_string_lossy().into_owned();
                    outer.asset.proxy_path = None;
                    outer.asset.media_type = rustcut::model::AssetType::Compound;
                    outer.timeline_start = first_start;
                    outer.duration = span;
                    outer.source_in = 0.0;
                    outer.speed = 1.0;
                    outer.reverse = false;
                    outer.transform = rustcut::model::Transform::default();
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
                    self.execute(Command::Batch { commands }, cx);
                    self.selected_clip = Some(outer.id.clone());
                    self.multi_selection = vec![outer.id.clone()];
                    self.status = format!("nested {} clip(s) into compound", selected.len()).into();
                    cx.notify();
        }
    }

    fn insert_social_hook_template(&mut self, cx: &mut Context<Self>) {
        // hook / value / CTA — the three-beat vertical-video openers creators
        // paste at the start of every clip
        let project = self.project().clone();
        let track_id = format!("social-template-track-{}", (self.playhead * 1000.0) as u64);
        let mut commands = vec![Command::AddTrack {
            track: rustcut::model::Track {
                id: track_id.clone(),
                name: "Social template".into(),
                kind: rustcut::model::TrackKind::Text,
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
            ("VALUE", "3 things you need to know", 1.45, 52.0, 0.0, "white"),
            ("CTA", "FOLLOW FOR PART 2", 1.3, 58.0, 115.0, "#7cffb2"),
        ];
        let mut cursor = start;
        let mut first_id = None;
        for (name, content, duration, font_size, y, color) in parts {
            let id = format!("social-{}-{}", name.to_lowercase(), (cursor * 1000.0) as u64);
            if first_id.is_none() {
                first_id = Some(id.clone());
            }
            let mut clip = rustcut::model::Clip::new_media(
                id.clone(),
                String::new(),
                rustcut::model::AssetType::Text,
                cursor,
                duration,
            );
            clip.name = name.into();
            clip.text_content = Some(content.into());
            clip.text_style = Some(rustcut::model::TextStyle {
                font_size: font_size * canvas_scale,
                color: color.into(),
                border_width: 4.0,
                shadow_y: 4.0,
                background_color: "black@0.25".into(),
                box_padding: 10.0,
                ..rustcut::model::TextStyle::default()
            });
            clip.transform.y = y * canvas_scale;
            clip.keyframes = vec![rustcut::model::KeyframeTrack {
                property: "opacity".into(),
                points: vec![
                    rustcut::model::Keyframe { time: 0.0, value: 0.0, easing: rustcut::model::Easing::EaseInOut, bezier: None },
                    rustcut::model::Keyframe { time: 0.14, value: 1.0, easing: rustcut::model::Easing::EaseInOut, bezier: None },
                    rustcut::model::Keyframe { time: (duration - 0.16).max(0.15), value: 1.0, easing: rustcut::model::Easing::EaseInOut, bezier: None },
                    rustcut::model::Keyframe { time: duration, value: 0.0, easing: rustcut::model::Easing::EaseInOut, bezier: None },
                ],
            }];
            commands.push(Command::AddClip {
                track_id: track_id.clone(),
                clip,
            });
            cursor += duration;
        }
        self.execute(Command::Batch { commands }, cx);
        self.selected_clip = first_id;
        self.status = "social hook template inserted".into();
        cx.notify();
    }

    fn remove_background_selected(&mut self, cx: &mut Context<Self>) {
        // CapCut-style one-click background removal, implemented locally and
        // honestly: detect a uniform corner/edge color and convert it into an
        // editable chroma-key effect. It handles green screens and solid-color
        // backgrounds without sending media to a cloud model; complex scenes
        // still get a clear refusal rather than a fake AI result.
        let Some(selected) = self.selected_clip.clone() else {
            self.status = "select a clip for background removal".into();
            cx.notify();
            return;
        };
        let Some((_, clip)) = self
            .project()
            .find_clip(&selected)
            .map(|(track, clip)| (track.clone(), clip.clone()))
        else {
            return;
        };
        if !matches!(clip.asset.media_type, AssetType::Video | AssetType::Image) {
            self.status = "background removal needs a video or image clip".into();
            cx.notify();
            return;
        }
        let clip_elapsed = if self.playhead >= clip.timeline_start
            && self.playhead <= clip.end()
        {
            self.playhead - clip.timeline_start
        } else {
            clip.duration * 0.5
        };
        let elapsed = clip_elapsed * clip.speed.max(0.000_001);
        let source_time = if clip.reverse {
            (clip.source_out() - elapsed).max(clip.source_in)
        } else {
            clip.source_in + elapsed
        };
        let output = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel", "error",
                "-ss", &format!("{source_time:.6}"),
                "-i", &clip.asset.path,
                "-frames:v", "1",
                "-vf", "scale=64:36",
                "-f", "rawvideo",
                "-pix_fmt", "rgb24",
                "-",
            ])
            .output();
        let Ok(output) = output else {
            self.status = "background analysis failed: ffmpeg unavailable".into();
            cx.notify();
            return;
        };
        if !output.status.success() || output.stdout.len() != 64 * 36 * 3 {
            self.status = "background analysis failed: no decodable frame".into();
            cx.notify();
            return;
        }
        let mut red = Vec::new();
        let mut green = Vec::new();
        let mut blue = Vec::new();
        for (corner_x, corner_y) in [(0usize, 0usize), (56, 0), (0, 30), (56, 30)] {
            for y in corner_y..corner_y + 6 {
                for x in corner_x..corner_x + 8 {
                    let index = (y * 64 + x) * 3;
                    red.push(output.stdout[index]);
                    green.push(output.stdout[index + 1]);
                    blue.push(output.stdout[index + 2]);
                }
            }
        }
        fn median(values: &mut [u8]) -> u8 {
            values.sort_unstable();
            values[values.len() / 2]
        }
        let r = median(&mut red);
        let g = median(&mut green);
        let b = median(&mut blue);
        let deviation = red
            .iter()
            .zip(&green)
            .zip(&blue)
            .map(|((rr, gg), bb)| {
                (f64::from(*rr) - f64::from(r)).abs()
                    + (f64::from(*gg) - f64::from(g)).abs()
                    + (f64::from(*bb) - f64::from(b)).abs()
            })
            .sum::<f64>()
            / (red.len() as f64 * 3.0);
        if deviation > 38.0 {
            self.status = "background is not uniform enough — use chroma key manually".into();
            cx.notify();
            return;
        }
        let mut effects = clip.effects.clone();
        effects.retain(|effect| effect.kind != rustcut::model::EffectKind::ChromaKey);
        effects.push(rustcut::model::Effect {
            id: format!("fx-{}", uuid_like()),
            kind: rustcut::model::EffectKind::ChromaKey,
            enabled: true,
            params: serde_json::json!({
                "color": format!("0x{r:02x}{g:02x}{b:02x}"),
                "similarity": 0.32,
                "blend": 0.08,
                "spill": 0.45
            }),
        });
        self.execute(Command::SetEffects {
            clip_id: selected,
            effects,
        }, cx);
        self.status = format!(
            "background removed with chroma #{r:02x}{g:02x}{b:02x} — tune similarity in effects"
        )
        .into();
        cx.notify();
    }

    fn measure_project_loudness(&mut self, cx: &mut Context<Self>) {
        let project = self.project().clone();
        self.status = "measuring project loudness...".into();
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            rustcut::audio::render_audio_mix(&project, std::path::Path::new("/tmp/.rustcut-loudness"))
                .map_err(|error| error.to_string())
                .and_then(|path| {
                    rustcut::media::measure_integrated_loudness(path).map_err(|error| error.to_string())
                })
        });
        cx.spawn(async move |this: gpui::WeakEntity<Self>, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.status = match result {
                    Ok(lufs) => format!("project loudness: {lufs:.1} LUFS integrated").into(),
                    Err(error) => format!("loudness measurement failed: {error}").into(),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn arrange_selected_grid(&mut self, cx: &mut Context<Self>) {
        // tile the selected clips into an even grid — split-screen collages
        // in one step
        let ids: Vec<String> = if self.multi_selection.len() > 1 {
            self.multi_selection.clone()
        } else {
            self.selected_clip.clone().into_iter().collect()
        };
        if ids.len() < 2 {
            self.status = "select multiple clips to arrange in a grid".into();
            cx.notify();
            return;
        }
        let project = self.project().clone();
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
        self.execute(Command::Batch { commands }, cx);
        self.status = format!("arranged {count} clips in a {columns}x{rows} grid").into();
        cx.notify();
    }

    fn normalize_selected_audio(&mut self, cx: &mut Context<Self>) {
        // measure integrated loudness and gain the clip toward -14 LUFS —
        // the streaming-platform standard loudness target
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some((_, clip)) = self
            .project()
            .find_clip(&selected)
            .map(|(t, c)| (t.clone(), c.clone()))
        else {
            return;
        };
        if !matches!(clip.asset.media_type, AssetType::Audio | AssetType::Video) {
            self.status = "select an audio or video clip to normalize".into();
            cx.notify();
            return;
        }
        match rustcut::media::measure_integrated_loudness(&clip.asset.path) {
            Ok(loudness) => {
                let gain_db = -14.0 - loudness;
                let volume = (clip.volume * 10_f64.powf(gain_db / 20.0)).clamp(0.0, 10.0);
                self.execute(Command::SetVolume {
                    clip_id: selected,
                    volume,
                }, cx);
                self.status = format!("normalized {loudness:.1} LUFS toward -14 LUFS").into();
            }
            Err(error) => {
                self.status = format!("loudness measurement failed: {error}").into();
            }
        }
        cx.notify();
    }

    fn apply_ken_burns(&mut self, variant: &str, cx: &mut Context<Self>) {
        // the classic documentary pan/zoom: linear keyframes over the clip's
        // whole duration — zoom in, zoom out, or lateral/diagonal drifts
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some(clip) = self
            .project()
            .find_clip(&selected)
            .map(|(_, c)| c.clone())
        else {
            return;
        };
        if !matches!(clip.asset.media_type, AssetType::Image | AssetType::Video) {
            self.status = "select an image or video clip for pan/zoom".into();
            cx.notify();
            return;
        }
        let duration = clip.duration.max(0.01);
        let (start_scale, end_scale, start_x, end_x, start_y, end_y) = match variant {
            "out" => (1.15, 1.0, 24.0, 0.0, -12.0, 0.0),
            "right" => (1.08, 1.08, -36.0, 36.0, 0.0, 0.0),
            "up" => (1.08, 1.08, 0.0, 0.0, 28.0, -28.0),
            _ => (1.0, 1.15, 0.0, -24.0, 0.0, 12.0),
        };
        let point = |time, value| rustcut::model::Keyframe {
            time,
            value,
            easing: rustcut::model::Easing::Linear,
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
            rustcut::model::KeyframeTrack {
                property: "transform.x".into(),
                points: vec![point(0.0, start_x), point(duration, end_x)],
            },
            rustcut::model::KeyframeTrack {
                property: "transform.y".into(),
                points: vec![point(0.0, start_y), point(duration, end_y)],
            },
            rustcut::model::KeyframeTrack {
                property: "transform.scale_x".into(),
                points: vec![point(0.0, start_scale), point(duration, end_scale)],
            },
            rustcut::model::KeyframeTrack {
                property: "transform.scale_y".into(),
                points: vec![point(0.0, start_scale), point(duration, end_scale)],
            },
        ]);
        self.execute(Command::SetKeyframes {
            clip_id: selected,
            keyframes,
        }, cx);
        self.status = format!("ken burns {variant} applied").into();
        cx.notify();
    }

    fn auto_white_balance_selected(&mut self, cx: &mut Context<Self>) {
        // gray-world white balance: measure the frame under the playhead
        // and write inverse channel gains as a custom colorbalance effect
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let Some((_, clip)) = self
            .project()
            .find_clip(&selected)
            .map(|(t, c)| (t.clone(), c.clone()))
        else {
            return;
        };
        if !matches!(clip.asset.media_type, AssetType::Video | AssetType::Image) {
            self.status = "select a video or image clip for auto color".into();
            cx.notify();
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
        match rustcut::editing::analyze_white_balance(
            &clip.asset.path,
            source_time,
            clip.asset.media_type == AssetType::Video,
        ) {
            Ok((red, green, blue)) => {
                let mut effects = clip.effects.clone();
                effects.retain(|effect| {
                    !matches!(
                        &effect.kind,
                        rustcut::model::EffectKind::Custom(filter)
                            if filter.starts_with("colorbalance=rm=")
                    )
                });
                effects.push(rustcut::model::Effect {
                    id: format!("fx-{}", uuid_like()),
                    kind: rustcut::model::EffectKind::Custom(format!(
                        "colorbalance=rm={red:.4}:gm={green:.4}:bm={blue:.4}"
                    )),
                    enabled: true,
                    params: serde_json::json!({}),
                });
                self.execute(Command::SetEffects {
                    clip_id: selected,
                    effects,
                }, cx);
                self.status = format!(
                    "auto white balance applied (r{red:.2} g{green:.2} b{blue:.2})"
                )
                .into();
            }
            Err(error) => {
                self.status = format!("white balance analysis failed: {error}").into();
            }
        }
        cx.notify();
    }

    fn auto_split_at_scenes(&mut self, cx: &mut Context<Self>) {
        // ffmpeg scene-cut detection: split the clip wherever the picture
        // changes abruptly — the first step of reframing or reordering
        // existing footage
        let Some(selected) = self.selected_clip.clone() else {
            self.status = "select a video clip for scene detection".into();
            cx.notify();
            return;
        };
        let project = self.project().clone();
        let Some((_, clip)) = project.find_clip(&selected).map(|(t, c)| (t.clone(), c.clone()))
        else {
            return;
        };
        if clip.asset.media_type != AssetType::Video {
            self.status = "select a video clip for scene detection".into();
            cx.notify();
            return;
        }
        let threshold = 0.3f64;
        self.status = "detecting scene changes...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let output = std::process::Command::new("ffmpeg")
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
                                if timeline > clip.timeline_start + 0.05
                                    && timeline < clip.end() - 0.05
                                {
                                    times.push(timeline);
                                }
                            }
                        }
                    }
                    times.sort_by(f64::total_cmp);
                    times.dedup_by(|left, right| (*left - *right).abs() < 0.1);
                    Ok::<Vec<f64>, String>(times)
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(times) => {
                        if times.is_empty() {
                            this.status = "no scene cuts detected".into();
                        } else {
                            let mut commands = Vec::new();
                            let mut current_id = selected.clone();
                            for (index, time) in times.iter().enumerate() {
                                let unique = format!("scene-{index}-{}", uuid_like());
                                commands.push(Command::SplitClip {
                                    clip_id: current_id.clone(),
                                    at: *time,
                                    left_id: format!("{unique}-left"),
                                    right_id: format!("{unique}-right"),
                                });
                                current_id = format!("{unique}-right");
                            }
                            let count = times.len();
                            this.execute(Command::Batch { commands }, cx);
                            this.status = format!("split at {count} scene cuts").into();
                        }
                    }
                    Err(error) => {
                        this.status = format!("scene detection failed: {error}").into();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn detect_beats_to_markers(&mut self, cx: &mut Context<Self>) {
        // music-video workflow: detect beats in the audio clip under the
        // playhead and drop markers, so cuts can be snapped to the beat
        let project = self.project().clone();
        let found = project
            .tracks
            .iter()
            .filter(|track| track.kind == rustcut::model::TrackKind::Audio)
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
                    .filter(|track| track.kind == rustcut::model::TrackKind::Audio)
                    .flat_map(|track| track.clips.iter().map(move |clip| (track, clip)))
                    .find(|(_, clip)| clip.asset.media_type == AssetType::Audio)
            });
        let Some((_, clip)) = found else {
            self.status = "no audio clip available for beat detection".into();
            cx.notify();
            return;
        };
        let clip = clip.clone();
        let path = clip.asset.path.clone();
        self.status = "detecting beats...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { rustcut::editing::detect_beat_times(&path) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(times) => {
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
                                marker: rustcut::model::Marker {
                                    id: format!("beat-{}", uuid_like()),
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
                            this.status = "no beats detected in clip range".into();
                        } else {
                            this.execute(Command::Batch { commands }, cx);
                            this.status = format!("{count} beat markers added").into();
                        }
                    }
                    Err(error) => {
                        this.status = format!("beat detection failed: {error}").into();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn detach_selected_audio(&mut self, cx: &mut Context<Self>) {
        // classic NLE detach: the video clip's audio becomes an independent
        // clip on an audio track so it can be moved, faded and mixed on its
        // own; the original video goes silent
        let Some(selected) = self.selected_clip.clone() else {
            return;
        };
        let project = self.project().clone();
        let Some((_, clip)) = project.find_clip(&selected).map(|(t, c)| (t.clone(), c.clone()))
        else {
            return;
        };
        if clip.asset.media_type != AssetType::Video {
            self.status = "select a video clip to detach audio".into();
            cx.notify();
            return;
        }
        let mut commands = Vec::new();
        let track_id = if let Some(track) = project
            .tracks
            .iter()
            .find(|track| track.kind == rustcut::model::TrackKind::Audio && !track.locked)
        {
            track.id.clone()
        } else {
            let track_id = format!("detached-audio-track-{}", uuid_like());
            commands.push(Command::AddTrack {
                track: rustcut::model::Track {
                    id: track_id.clone(),
                    name: "Detached audio".into(),
                    kind: rustcut::model::TrackKind::Audio,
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
        audio_clip.id = format!("detached-audio-{}", uuid_like());
        audio_clip.name = format!("{} audio", clip.name);
        audio_clip.transform = rustcut::model::Transform::default();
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
        self.execute(Command::Batch { commands }, cx);
        self.status = "audio detached to audio track".into();
        cx.notify();
    }

    fn auto_reframe_selected(&mut self, cx: &mut Context<Self>) {
        // CapCut-style auto reframe: track the action and animate the crop
        // window so it stays centered in the current canvas aspect — the
        // vertical-conversion workflow without hand-keyframing
        let Some(selected) = self.selected_clip.clone() else {
            self.status = "select a clip to auto-reframe".into();
            cx.notify();
            return;
        };
        let project = self.project().clone();
        let Some((_track, clip)) = project.find_clip(&selected).map(|(t, c)| (t.clone(), c.clone()))
        else {
            return;
        };
        if clip.asset.media_type != AssetType::Video {
            self.status = "auto-reframe needs a video clip".into();
            cx.notify();
            return;
        }
        let canvas = project.canvas.clone();
        let target_aspect = canvas.width as f64 / canvas.height.max(1) as f64;
        if target_aspect >= 1.7 {
            self.status = "auto-reframe pays off on vertical/square canvases".into();
            cx.notify();
            return;
        }
        let frame_rate = project.frame_rate;
        self.status = "analyzing motion for reframe...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let analyzed = cx
                .background_executor()
                .spawn(async move {
                    rustcut::reframe::analyze_motion_centers(&clip, frame_rate)
                })
                .await;
            this.update(cx, |this, cx| {
                match analyzed {
                    Ok(centers) => {
                        let Some((_, live)) = this.project().find_clip(&selected).map(|(t, c)| (t.clone(), c.clone())) else {
                            return;
                        };
                        let info = rustcut::media::probe_media_lenient(std::path::Path::new(&live.asset.path)).ok();
                        let (Some(width), Some(height)) = info.as_ref().map(|i| (i.width, i.height)).unwrap_or((None, None)) else {
                            this.status = "reframe needs probed source dimensions".into();
                            cx.notify();
                            return;
                        };
                        let Some(tracks) = rustcut::reframe::reframe_keyframes(
                            &centers, width, height, target_aspect,
                        ) else {
                            this.status = "canvas is not narrower than the source".into();
                            cx.notify();
                            return;
                        };
                        let mut keyframes = live.keyframes.clone();
                        keyframes.retain(|track| !track.property.starts_with("crop."));
                        keyframes.extend(tracks);
                        this.execute(
                            Command::SetKeyframes {
                                clip_id: selected.clone(),
                                keyframes,
                            },
                            cx,
                        );
                        this.status = format!("auto-reframed from {} motion samples", centers.len()).into();
                        cx.notify();
                    }
                    Err(error) => {
                        this.status = format!("reframe analysis failed: {error}").into();
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn cut_silence_selected(&mut self, cx: &mut Context<Self>) {
        // podcast/talking-head workflow: analyze loudness, remove silent
        // ranges and ripple the timeline closed — one undoable step
        let Some(selected) = self.selected_clip.clone() else {
            self.status = "select a clip to cut silence".into();
            cx.notify();
            return;
        };
        let project = self.project().clone();
        let Some((_track, clip)) = project.find_clip(&selected).map(|(t, c)| (t.clone(), c.clone()))
        else {
            return;
        };
        if !matches!(clip.asset.media_type, AssetType::Video | AssetType::Audio) {
            self.status = "select a video or audio clip to cut silence".into();
            cx.notify();
            return;
        }
        if clip.reverse || clip.keyframes.iter().any(|track| track.property == "speed") {
            self.status = "silence cutting requires forward constant-speed media".into();
            cx.notify();
            return;
        }
        let source_duration = clip.source_out() - clip.source_in;
        if source_duration <= 0.2 {
            self.status = "clip is too short for silence cutting".into();
            cx.notify();
            return;
        }
        let path = clip.asset.path.clone();
        let source_in = clip.source_in;
        let source_out = clip.source_out();
        self.status = "analyzing silence...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    rustcut::editing::detect_silence_intervals(
                        &path, source_in, source_out, -35.0, 0.4,
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(silences) => {
                        if silences.is_empty() {
                            this.status = "no silence detected".into();
                            cx.notify();
                            return;
                        }
                        let Some((track, clip)) = this
                            .project()
                            .find_clip(&selected)
                            .map(|(t, c)| (t.clone(), c.clone()))
                        else {
                            return;
                        };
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
                            this.status = "the whole clip is silent".into();
                            cx.notify();
                            return;
                        }
                        let mut commands = vec![Command::RemoveClip {
                            clip_id: selected.clone(),
                        }];
                        let mut timeline_cursor = clip.timeline_start;
                        for (index, (start, end)) in audible.iter().enumerate() {
                            let mut segment = clip.clone();
                            segment.id = format!("silence-cut-{index}-{}", uuid_like());
                            segment.name = format!("{} · {}", clip.name, index + 1);
                            segment.timeline_start = timeline_cursor;
                            segment.duration = (end - start) / speed;
                            segment.source_in = clip.source_in + start;
                            segment.keyframes = rustcut::editing::slice_constant_speed_keyframes(
                                &clip.keyframes,
                                *start,
                                *end,
                                speed,
                            );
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
                        this.execute(Command::Batch { commands }, cx);
                        this.selected_clip = None;
                        this.multi_selection.clear();
                        this.status = format!(
                            "silence removed into {} segments, rippled {:.2}s",
                            audible.len(),
                            removed_duration
                        )
                        .into();
                    }
                    Err(error) => {
                        this.status = format!("silence analysis failed: {error}").into();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn cut_fillers_selected(&mut self, cx: &mut Context<Self>) {
        // talking-head cleanup: transcribe with word timestamps, cut the
        // filler words (um/uh/эм/эээ...) and ripple the timeline closed —
        // same segmenting machinery as silence cutting, different detector
        let Some(selected) = self.selected_clip.clone() else {
            self.status = "select a clip to cut fillers".into();
            cx.notify();
            return;
        };
        let project = self.project().clone();
        let Some((_track, clip)) = project.find_clip(&selected).map(|(t, c)| (t.clone(), c.clone()))
        else {
            return;
        };
        if !matches!(clip.asset.media_type, AssetType::Video | AssetType::Audio) {
            self.status = "select a video or audio clip to cut fillers".into();
            cx.notify();
            return;
        }
        if clip.reverse || (clip.speed - 1.0).abs() > 0.001 {
            self.status = "filler cutting needs forward 1x media".into();
            cx.notify();
            return;
        }
        let path = clip.asset.path.clone();
        let range_start = clip.source_in;
        let range_end = clip.source_out();
        let script = std::path::PathBuf::from("scripts/fillers.py");
        let script = if script.exists() {
            script
        } else if let Some(root) = self.project_path.as_ref().and_then(|p| p.parent().and_then(|p| p.parent())) {
            root.join("scripts/fillers.py")
        } else {
            script
        };
        self.status = "transcribing for filler detection...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let output = std::process::Command::new("python3")
                        .arg(&script)
                        .arg(&path)
                        .arg(format!("{range_start:.3}"))
                        .arg(format!("{range_end:.3}"))
                        .output()
                        .map_err(|error| error.to_string())?;
                    if !output.status.success() {
                        return Err(String::from_utf8_lossy(&output.stderr)
                            .lines()
                            .last()
                            .unwrap_or("filler detection failed")
                            .to_string());
                    }
                    let mut intervals = Vec::new();
                    for line in String::from_utf8_lossy(&output.stdout).lines() {
                        let mut parts = line.split_whitespace();
                        if let (Some(start), Some(end)) = (
                            parts.next().and_then(|v| v.parse::<f64>().ok()),
                            parts.next().and_then(|v| v.parse::<f64>().ok()),
                        ) {
                            // word timestamps are source-media time; shift
                            // into the clip's used range
                            intervals.push((start, end));
                        }
                    }
                    Ok::<Vec<(f64, f64)>, String>(intervals)
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(fillers) => {
                        if fillers.is_empty() {
                            this.status = "no filler words detected".into();
                            cx.notify();
                            return;
                        }
                        let Some((track, clip)) = this
                            .project()
                            .find_clip(&selected)
                            .map(|(t, c)| (t.clone(), c.clone()))
                        else {
                            return;
                        };
                        let source_duration = clip.source_out() - clip.source_in;
                        // clamp into the used source range, relative to source_in
                        let mut removals: Vec<(f64, f64)> = fillers
                            .iter()
                            .map(|(start, end)| (start - clip.source_in, end - clip.source_in))
                            .filter(|(start, end)| *end > 0.0 && *start < source_duration)
                            .map(|(start, end)| (start.max(0.0), end.min(source_duration)))
                            .collect();
                        removals.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                        removals.dedup_by(|next, previous| {
                            if next.0 < previous.1 {
                                previous.1 = previous.1.max(next.1);
                                true
                            } else {
                                false
                            }
                        });
                        let mut kept = Vec::new();
                        let mut cursor = 0.0f64;
                        for (start, end) in removals {
                            if start > cursor + 0.05 {
                                kept.push((cursor, start));
                            }
                            cursor = cursor.max(end);
                        }
                        if cursor < source_duration - 0.05 {
                            kept.push((cursor, source_duration));
                        }
                        if kept.is_empty() {
                            this.status = "the whole clip is fillers — nothing kept".into();
                            cx.notify();
                            return;
                        }
                        let speed = clip.speed.max(0.000_001);
                        let mut commands = vec![Command::RemoveClip {
                            clip_id: selected.clone(),
                        }];
                        let mut timeline_cursor = clip.timeline_start;
                        for (index, (start, end)) in kept.iter().enumerate() {
                            let mut segment = clip.clone();
                            segment.id = format!("filler-cut-{index}-{}", uuid_like());
                            segment.name = format!("{} · {}", clip.name, index + 1);
                            segment.timeline_start = timeline_cursor;
                            segment.duration = (end - start) / speed;
                            segment.source_in = clip.source_in + start;
                            segment.keyframes = rustcut::editing::slice_constant_speed_keyframes(
                                &clip.keyframes, *start, *end, speed,
                            );
                            segment.transition_out = None;
                            timeline_cursor += segment.duration;
                            commands.push(Command::AddClip {
                                track_id: track.id.clone(),
                                clip: segment,
                            });
                        }
                        let removed_duration = (clip.duration
                            - kept.iter().map(|(start, end)| (end - start) / speed).sum::<f64>())
                        .max(0.0);
                        if removed_duration > 0.000_001 {
                            commands.push(Command::RippleShiftAfter {
                                at: clip.end(),
                                delta: -removed_duration,
                            });
                        }
                        let filler_count = fillers.len();
                        this.execute(Command::Batch { commands }, cx);
                        this.selected_clip = None;
                        this.multi_selection.clear();
                        this.status = format!(
                            "{filler_count} fillers removed into {} segments, rippled {:.2}s",
                            kept.len(),
                            removed_duration
                        )
                        .into();
                    }
                    Err(error) => {
                        this.status = format!("filler detection failed: {error}").into();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_face_blur(&mut self, cx: &mut Context<Self>) {
        // privacy workflow: duplicate the primary clip onto an overlay with
        // an ellipse mask + pixelate, then face-track the mask position so
        // the blur follows faces through the shot
        let Some(primary_track) = self.project().primary_video_track().cloned() else {
            self.status = "face blur requires a primary video track".into();
            cx.notify();
            return;
        };
        let Some(source_clip) = primary_track
            .ordered_clips()
            .into_iter()
            .find(|clip| clip.enabled && clip.timeline_start <= self.playhead && self.playhead < clip.end())
            .cloned()
        else {
            self.status = "no primary video clip at playhead".into();
            cx.notify();
            return;
        };
        let overlay_track = self
            .project()
            .tracks
            .iter()
            .find(|track| {
                track.id != primary_track.id
                    && matches!(track.kind, rustcut::model::TrackKind::Video | rustcut::model::TrackKind::Sticker)
                    && !track.locked
            })
            .cloned();
        let mut commands = Vec::new();
        let track_id = if let Some(track) = &overlay_track {
            track.id.clone()
        } else {
            let track_id = format!("face-blur-track-{}", uuid_like());
            commands.push(Command::AddTrack {
                track: rustcut::model::Track {
                    id: track_id.clone(),
                    name: "Face blur".into(),
                    kind: rustcut::model::TrackKind::Video,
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
        blur_clip.id = format!("face-blur-{}", uuid_like());
        blur_clip.name = "Tracked face blur".into();
        blur_clip.transition_out = None;
        blur_clip.volume = 0.0;
        blur_clip.mask = Some(rustcut::model::Mask {
            kind: rustcut::model::MaskKind::Ellipse,
            x: 0.5,
            y: 0.5,
            width: 0.16,
            height: 0.16,
            feather: 0.04,
            rotation_degrees: 0.0,
            points: Vec::new(),
            invert: false,
        });
        blur_clip.effects.clear();
        blur_clip.effects.push(rustcut::model::Effect {
            id: format!("fx-{}", uuid_like()),
            kind: rustcut::model::EffectKind::Pixelate,
            enabled: true,
            params: serde_json::json!({"size": 18.0}),
        });
        let blur_clip_id = blur_clip.id.clone();
        commands.push(Command::AddClip {
            track_id,
            clip: blur_clip,
        });
        self.execute(Command::Batch { commands }, cx);
        self.selected_clip = Some(blur_clip_id);
        self.status = "tracking faces for blur...".into();
        cx.notify();
        self.start_motion_tracking_mask(cx);
    }

    fn start_planar_tracking(&mut self, cx: &mut Context<Self>) {
        // multi-point planar tracking: follows a textured surface patch
        // through the clip and writes corner-pin keyframes, so overlays can
        // be pinned to a moving/rotating plane like a screen or sign
        let Some(selected) = self.selected_clip.clone() else {
            self.status = "select a clip to planar track".into();
            cx.notify();
            return;
        };
        let project = self.project().clone();
        let Some((target_track, target_clip)) = project
            .find_clip(&selected)
            .map(|(track, clip)| (track.clone(), clip.clone()))
        else {
            return;
        };
        let Some(primary_track) = project.primary_video_track() else {
            self.status = "planar tracking requires a primary video track".into();
            cx.notify();
            return;
        };
        let target_is_primary = target_track.id == primary_track.id;
        let source_clip = if target_is_primary {
            target_clip.clone()
        } else {
            let Some(source) = primary_track.ordered_clips().into_iter().find(|clip| {
                clip.enabled
                    && clip.timeline_start <= self.playhead
                    && self.playhead < clip.end()
            }) else {
                self.status = "no primary video clip at playhead for planar tracking".into();
                cx.notify();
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
            cx.notify();
            return;
        }
        let frame_rate = project.frame_rate;
        self.status = "planar tracking...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    rustcut::tracking::track_planar_motion(
                        &source_clip,
                        frame_rate,
                        None,
                        (0.36, 0.36),
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok((tracked, confidence)) => {
                        if let Some((_, clip)) = this
                            .project()
                            .find_clip(&selected)
                            .map(|(t, c)| (t.clone(), c.clone()))
                        {
                            let mut keyframes = clip.keyframes.clone();
                            keyframes.retain(|track| {
                                !track.property.starts_with("effect.corner_pin.")
                            });
                            keyframes.extend(tracked);
                            let mut effects = clip.effects.clone();
                            if !effects
                                .iter()
                                .any(|effect| effect.kind == rustcut::model::EffectKind::CornerPin)
                            {
                                effects.push(rustcut::model::Effect {
                                    id: format!("fx-{}", uuid_like()),
                                    kind: rustcut::model::EffectKind::CornerPin,
                                    enabled: true,
                                    params: serde_json::json!({"x0": 0.0, "y0": 0.0, "x1": 1.0, "y1": 0.0, "x2": 0.0, "y2": 1.0, "x3": 1.0, "y3": 1.0}),
                                });
                            }
                            this.execute(
                                Command::Batch {
                                    commands: vec![
                                        Command::SetEffects {
                                            clip_id: selected.clone(),
                                            effects,
                                        },
                                        Command::SetKeyframes {
                                            clip_id: selected.clone(),
                                            keyframes,
                                        },
                                    ],
                                },
                                cx,
                            );
                            this.status = format!(
                                "planar tracking applied to corner pin (confidence {:.0}%)",
                                confidence * 100.0
                            )
                            .into();
                        }
                    }
                    Err(error) => {
                        this.status = format!("planar tracking failed: {error}").into();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn multicam_sync_selected(&mut self, cx: &mut Context<Self>) {
        // cross-correlate the angles' audio and shift clips so simultaneous
        // recordings line up — the reference is the topmost selected angle
        let ids: Vec<String> = if self.multi_selection.len() > 1 {
            self.multi_selection.clone()
        } else {
            self.selected_clip.clone().into_iter().collect()
        };
        if ids.len() < 2 {
            self.status = "select at least two angle clips to synchronize".into();
            cx.notify();
            return;
        }
        let project = self.project().clone();
        let track_order: std::collections::HashMap<_, _> = project
            .tracks
            .iter()
            .enumerate()
            .map(|(index, track)| (track.id.clone(), index))
            .collect();
        let mut members: Vec<_> = ids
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
            .collect();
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
            cx.notify();
            return;
        }
        let Some((_, _, reference)) = members.first().cloned() else {
            return;
        };
        let targets: Vec<_> = members.into_iter().skip(1).map(|(_, _, clip)| clip).collect();
        self.status = "synchronizing multicam audio...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut positions = vec![(reference.id.clone(), reference.timeline_start)];
                    for target in &targets {
                        let duration = reference
                            .source_duration()
                            .min(target.source_duration())
                            .clamp(1.0, 30.0);
                        let delay = rustcut::multicam::estimate_audio_delay(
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
                    Ok::<Vec<(String, f64)>, String>(
                        positions
                            .into_iter()
                            .map(|(id, position)| (id, position + shift))
                            .collect(),
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(positions) => {
                        let mut commands = Vec::new();
                        for (clip_id, new_start) in positions {
                            if let Some((track, clip)) = this
                                .project()
                                .find_clip(&clip_id)
                                .map(|(t, c)| (t.clone(), c.clone()))
                                && (clip.timeline_start - new_start).abs() > 0.000_001 {
                                    commands.push(Command::MoveClip {
                                        clip_id: clip_id.clone(),
                                        new_start: new_start.max(0.0),
                                        target_track_id: track.id.clone(),
                                    });
                                }
                        }
                        if commands.is_empty() {
                            this.status = "angles already aligned".into();
                        } else {
                            this.execute(Command::Batch { commands }, cx);
                            this.status = "multicam angles synchronized".into();
                        }
                    }
                    Err(error) => {
                        this.status = format!("multicam sync failed: {error}").into();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn multicam_group_selected(&mut self, cx: &mut Context<Self>) {
        // group the selected angle clips into a multicam bundle: only one
        // angle is enabled at a time, number keys cut between them
        let ids: Vec<String> = if self.multi_selection.len() > 1 {
            self.multi_selection.clone()
        } else {
            self.selected_clip.clone().into_iter().collect()
        };
        if ids.len() < 2 {
            self.status = "select at least two angle clips".into();
            cx.notify();
            return;
        }
        let group_id = format!("multicam-{}", uuid_like());
        let project = self.project().clone();
        let track_order: std::collections::HashMap<_, _> = project
            .tracks
            .iter()
            .enumerate()
            .map(|(index, track)| (track.id.clone(), index))
            .collect();
        let mut members: Vec<_> = ids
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
            .collect();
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
        self.execute(Command::Batch { commands }, cx);
        self.status = format!(
            "multicam angles grouped; angle {} active, press 1-9 to cut",
            active_index + 1
        )
        .into();
        cx.notify();
    }

    fn multicam_cut(&mut self, angle: usize, cx: &mut Context<Self>) {
        let project = self.project().clone();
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
            cx.notify();
            return;
        };
        let track_order: std::collections::HashMap<_, _> = project
            .tracks
            .iter()
            .enumerate()
            .map(|(index, track)| (track.id.clone(), index + 1))
            .collect();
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
            cx.notify();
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
                let safe: String = clip
                    .id
                    .chars()
                    .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
                    .collect();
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
            cx.notify();
            return;
        }
        self.execute(Command::Batch { commands }, cx);
        self.status = format!("multicam angle {angle} active").into();
        cx.notify();
    }

    fn start_motion_tracking(&mut self, cx: &mut Context<Self>) {
        self.start_motion_tracking_mode(false, cx);
    }

    fn start_motion_tracking_mask(&mut self, cx: &mut Context<Self>) {
        // face-track but write the motion into the selected clip's mask
        // position instead of its transform — the face-blur workflow
        self.motion_track_mask_target = true;
        self.start_motion_tracking_mode(true, cx);
    }

    fn start_motion_tracking_mode(&mut self, face: bool, cx: &mut Context<Self>) {
        // template-track the primary video's motion and apply it to the
        // selected clip: inverted (stabilize) when the selection IS the
        // primary clip, or attached (follow the background) for overlays
        let Some(selected) = self.selected_clip.clone() else {
            self.status = "select a clip to motion track".into();
            cx.notify();
            return;
        };
        let project = self.project().clone();
        let Some((target_track, target_clip)) = project
            .find_clip(&selected)
            .map(|(track, clip)| (track.clone(), clip.clone()))
        else {
            return;
        };
        let Some(primary_track) = project.primary_video_track() else {
            self.status = "motion tracking requires a primary video track".into();
            cx.notify();
            return;
        };
        let target_is_primary = target_track.id == primary_track.id;
        let source_clip = if target_is_primary {
            target_clip.clone()
        } else {
            let Some(source) = primary_track.ordered_clips().into_iter().find(|clip| {
                clip.enabled
                    && clip.timeline_start <= self.playhead
                    && self.playhead < clip.end()
            }) else {
                self.status = "no primary video clip at playhead for tracking".into();
                cx.notify();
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
            cx.notify();
            return;
        }
        let frame_rate = project.frame_rate;
        let canvas_width = project.canvas.width;
        let canvas_height = project.canvas.height;
        let base_x = target_clip.transform.x;
        let base_y = target_clip.transform.y;
        let base_scale = target_clip.transform.scale_x;
        let base_rotation = target_clip.transform.rotation_degrees;
        let invert = target_is_primary;
        self.status = if face {
            "tracking faces...".into()
        } else if invert {
            "stabilizing selected clip...".into()
        } else {
            "tracking background motion for overlay...".into()
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if face {
                        rustcut::tracking::track_face_motion(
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
                    } else {
                        rustcut::tracking::track_center_motion(
                            &source_clip,
                            frame_rate,
                            canvas_width,
                            canvas_height,
                            None,
                            base_x,
                            base_y,
                            base_scale,
                            base_rotation,
                            invert,
                        )
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok((tracked, confidence)) => {
                        let mask_target = this.motion_track_mask_target;
                        this.motion_track_mask_target = false;
                        if let Some((_, clip)) = this
                            .project()
                            .find_clip(&selected)
                            .map(|(t, c)| (t.clone(), c.clone()))
                        {
                            if mask_target {
                                let Some(mask) = clip.mask.clone() else {
                                    this.status = "selected clip has no mask to track".into();
                                    cx.notify();
                                    return;
                                };
                                let canvas_w = this.project().canvas.width.max(1) as f64;
                                let canvas_h = this.project().canvas.height.max(1) as f64;
                                let base_rotation = clip.transform.rotation_degrees;
                                let mut converted = Vec::new();
                                for track in tracked {
                                    match track.property.as_str() {
                                        "transform.x" => converted.push(rustcut::model::KeyframeTrack {
                                            property: "mask.x".into(),
                                            points: track
                                                .points
                                                .into_iter()
                                                .map(|mut point| {
                                                    point.value = mask.x
                                                        + (point.value - clip.transform.x) / canvas_w;
                                                    point
                                                })
                                                .collect(),
                                        }),
                                        "transform.y" => converted.push(rustcut::model::KeyframeTrack {
                                            property: "mask.y".into(),
                                            points: track
                                                .points
                                                .into_iter()
                                                .map(|mut point| {
                                                    point.value = mask.y
                                                        + (point.value - clip.transform.y) / canvas_h;
                                                    point
                                                })
                                                .collect(),
                                        }),
                                        "transform.scale_x" => converted.push(rustcut::model::KeyframeTrack {
                                            property: "mask.width".into(),
                                            points: track
                                                .points
                                                .into_iter()
                                                .map(|mut point| {
                                                    point.value = mask.width
                                                        * (point.value / clip.transform.scale_x.max(0.000_001));
                                                    point
                                                })
                                                .collect(),
                                        }),
                                        "transform.rotation_degrees" => converted.push(rustcut::model::KeyframeTrack {
                                            property: "mask.rotation".into(),
                                            points: track
                                                .points
                                                .into_iter()
                                                .map(|mut point| {
                                                    point.value = mask.rotation_degrees + point.value - base_rotation;
                                                    point
                                                })
                                                .collect(),
                                        }),
                                        _ => {}
                                    }
                                }
                                let mut keyframes = clip.keyframes.clone();
                                keyframes.retain(|track| {
                                    !matches!(
                                        track.property.as_str(),
                                        "mask.x" | "mask.y" | "mask.width" | "mask.height" | "mask.rotation"
                                    )
                                });
                                keyframes.extend(converted);
                                this.execute(
                                    Command::SetKeyframes {
                                        clip_id: selected.clone(),
                                        keyframes,
                                    },
                                    cx,
                                );
                                this.status = format!(
                                    "face tracking applied to mask (confidence {:.0}%)",
                                    confidence * 100.0
                                )
                                .into();
                            } else {
                                let mut keyframes = clip.keyframes.clone();
                                keyframes.retain(|track| {
                                    !matches!(
                                        track.property.as_str(),
                                        "transform.x"
                                            | "transform.y"
                                            | "transform.scale_x"
                                            | "transform.scale_y"
                                            | "transform.rotation_degrees"
                                    )
                                });
                                keyframes.extend(tracked);
                                this.execute(
                                    Command::SetKeyframes {
                                        clip_id: selected.clone(),
                                        keyframes,
                                    },
                                    cx,
                                );
                                this.status = format!(
                                    "motion tracking applied (confidence {:.0}%)",
                                    confidence * 100.0
                                )
                                .into();
                            }
                        }
                    }
                    Err(error) => {
                        this.status = format!("motion tracking failed: {error}").into();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn close_transient_ui(&mut self) {
        self.show_help = false;
        self.show_settings = false;
        self.show_export = false;
        self.show_transition_picker = false;
        self.show_effect_picker = false;
        self.context_menu = None;
        self.track_menu = None;
    }

    fn open_project_path(&mut self, path: &str, cx: &mut Context<Self>) {
        match load_project_recovering(std::path::Path::new(path)) {
            Ok((project, recovered)) => {
                let playhead = initial_playhead(&project);
                self.close_transient_ui();
                self.engine = CommandEngine::new(project);
                self.project_path = Some(std::path::PathBuf::from(path));
                self.selected_clip = None;
                self.multi_selection.clear();
                self.export_in = None;
                self.export_out = None;
                self.playhead = playhead;
                self.playing = false;
                self.preview_at = -1.0;
                self.preview_cache.clear();
        self.render_generation += 1;
                self.preview_cache_order.clear();
                self.preview = None;
                self.waveforms.clear();
                self.filmstrips.clear();
                self.audio_mix_dirty = true;
                self.audio_mix_ready = false;
                self.dirty_since = None;
                self.schedule_pool_proxies(cx);
                self.status = if recovered {
                    format!("recovered autosave of {path}").into()
                } else {
                    format!("opened {path}").into()
                };
                self.render_preview_frame(cx);
            }
            Err(error) => {
                self.status = format!("open failed: {error}").into();
            }
        }
        cx.notify();
    }

    fn add_media_at_playhead(&mut self, path: &str, media_type: AssetType, cx: &mut Context<Self>) {
        self.add_media_at_playhead_to(path, media_type, None, cx);
    }

    fn add_media_at_playhead_to(
        &mut self,
        path: &str,
        media_type: AssetType,
        preferred_track_kind: Option<rustcut::model::TrackKind>,
        cx: &mut Context<Self>,
    ) {
        // first compatible track with room at the playhead; if everything
        // is occupied, a fresh track — inserting never fails with overlaps
        let playhead = self.playhead;
        // the caller's media_type is a hint — the probe decides: stills get
        // the NLE-standard 5s instead of their single frame length, and
        // audio-only media never lands on a video track
        let info = rustcut::media::probe_media_lenient(path).ok();
        let is_image = info
            .as_ref()
            .is_some_and(|info| is_still_image_codec(info.video_codec.as_deref()));
        let is_audio_only = info.as_ref().is_some_and(|info| {
            info.video_codec.is_none() && info.audio_codec.is_some()
        });
        let media_type = if is_image {
            AssetType::Image
        } else if is_audio_only {
            AssetType::Audio
        } else {
            media_type
        };
        let duration = if is_image {
            5.0
        } else if media_type == AssetType::Lottie {
            rustcut::lottie::probe(std::path::Path::new(path))
                .map(|info| info.frames as f64 / info.fps.max(1.0))
                .unwrap_or(5.0)
                .max(0.5)
        } else {
            info.as_ref()
                .map(|info| info.duration)
                .filter(|duration| duration.is_finite() && *duration > 0.1)
                .unwrap_or(5.0)
                .max(0.5)
        };
        let want_audio = media_type == AssetType::Audio;
        let wanted_kind = preferred_track_kind.unwrap_or(if want_audio {
            rustcut::model::TrackKind::Audio
        } else {
            rustcut::model::TrackKind::Video
        });
        let track_id = self
            .project()
            .tracks
            .iter()
            .rev()
            .find(|track| {
                track.kind == wanted_kind
                    && !track.locked
                    && !track.clips.iter().any(|c| {
                        playhead < c.timeline_start + c.duration
                            && playhead + duration > c.timeline_start
                    })
            })
            .map(|track| track.id.clone());
        let clip = rustcut::model::Clip::new_media(
            format!("clip-{}", uuid_like()),
            path.to_string(),
            media_type,
            self.playhead,
            duration,
        );
        if let Some(track_id) = track_id {
            self.execute(Command::AddClip { track_id, clip }, cx);
            return;
        }
        // Creating a lane and placing the clip is one user action, so it must
        // also be one undo step instead of an invisible two-step transaction.
        let label = match wanted_kind {
            rustcut::model::TrackKind::Video => "video",
            rustcut::model::TrackKind::Audio => "audio",
            rustcut::model::TrackKind::Text => "text",
            rustcut::model::TrackKind::Sticker => "sticker",
            rustcut::model::TrackKind::Adjustment => "adjustment",
        };
        let count = self.project().tracks.len();
        let track = rustcut::model::Track {
            id: format!("track-{}", uuid_like()),
            name: format!("{} {}", label, count + 1),
            kind: wanted_kind,
            muted: false,
            visible: true,
            solo: false,
            locked: false,
            volume: 1.0,
            volume_keyframes: Vec::new(),
            ducking: 0.0,
            height: 42.0,
            clips: Vec::new(),
        };
        let track_id = track.id.clone();
        self.execute(
            Command::Batch {
                commands: vec![
                    Command::AddTrack { track, index: None },
                    Command::AddClip { track_id, clip },
                ],
            },
            cx,
        );
    }

    fn toggle_screen_recording(&mut self, cx: &mut Context<Self>) {
        if let Some((mut child, path, started)) = self.screen_recording.take() {
            // ffmpeg finalizes the file cleanly on SIGINT — a hard kill
            // loses the buffered stream entirely (verified: SIGKILL leaves
            // a zero-byte file even seconds in), and piped stdin 'q' is not
            // honored in this build
            unsafe {
                libc::kill(child.id() as i32, libc::SIGINT);
            }
            let done = path.clone();
            let secs = started.elapsed().as_secs();
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .spawn(async move {
                        let _ = child.wait();
                    })
                    .await;
                this.update(cx, |this, cx| {
                    if done.exists() {
                        this.import_to_pool(&done, cx);
                        this.status = format!("screen recording saved ({}s)", secs).into();
                    } else {
                        this.status = "screen recording failed — no output".into();
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
            cx.notify();
            return;
        }
        let display = std::env::var("CAPTURE_DISPLAY")
            .or_else(|_| std::env::var("DISPLAY"))
            .unwrap_or_else(|_| ":0".into());
        let dir = self
            .project_path
            .as_ref()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .unwrap_or_else(std::env::temp_dir);
        let path = dir.join(format!(
            "screen-recording-{}.mkv",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        ));
        // capture the full X screen with the cursor burned in — the same
        // pipeline a user would run by hand, one click instead
        let child = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "x11grab",
                "-draw_mouse",
                "1",
                "-framerate",
                "30",
                "-i",
                &display,
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-crf",
                "23",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&path)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match child {
            Ok(child) => {
                self.screen_recording = Some((child, path, std::time::Instant::now()));
                self.status = "recording screen — click again to stop".into();
            }
            Err(_) => {
                self.status = "screen recording unavailable (ffmpeg x11grab missing)".into();
            }
        }
        cx.notify();
    }

    fn import_to_pool(&mut self, path: &PathBuf, cx: &mut Context<Self>) {
        // network streams (http/https/rtsp/rtmp) never exist on disk — ffprobe
        // and ffmpeg both read them natively, so only local paths are checked
        let is_network_stream = {
            let text = path.to_string_lossy();
            text.starts_with("http://")
                || text.starts_with("https://")
                || text.starts_with("rtsp://")
                || text.starts_with("rtmp://")
        };
        if !is_network_stream && !path.exists() {
            self.status = format!("import failed: {} does not exist", path.display()).into();
            cx.notify();
            return;
        }
        let media_path = path.to_string_lossy().into_owned();
        // lottie animations are json, not media — detect before the probe
        // rejects them; rlottie handles the parsing from here on
        if rustcut::lottie::is_lottie_json(path) {
            if rustcut::lottie::probe(path).is_ok() {
                self.execute(
                    Command::AddToMediaPool {
                        asset: rustcut::model::AssetRef {
                            path: media_path.clone(),
                            proxy_path: None,
                            media_type: rustcut::model::AssetType::Lottie,
                        },
                    },
                    cx,
                );
                self.status = format!("imported lottie {}", path.display()).into();
            } else {
                self.status = format!("import failed: {} is not a valid lottie", path.display()).into();
            }
            cx.notify();
            return;
        }
        // if even the lenient probe cannot parse the file, no ffmpeg pipeline
        // will read it either — refuse the import instead of binning garbage
        let Ok(info) = rustcut::media::probe_media_lenient(path) else {
            self.status = format!("import failed: {} is not readable media", path.display()).into();
            cx.notify();
            return;
        };
        if info.video_codec.is_none() && info.audio_codec.is_none() {
            self.status = format!("import failed: {} has no media streams", path.display()).into();
            cx.notify();
            return;
        }
        if info.duration.is_finite() && info.duration > 0.0 {
            self.pool_durations.insert(media_path.clone(), info.duration);
        }
        let media_type = if is_still_image_codec(info.video_codec.as_deref()) {
            rustcut::model::AssetType::Image
        } else if info.video_codec.is_some() {
            rustcut::model::AssetType::Video
        } else {
            rustcut::model::AssetType::Audio
        };
        self.execute(
            Command::AddToMediaPool {
                asset: rustcut::model::AssetRef {
                    path: media_path.clone(),
                    proxy_path: None,
                    media_type,
                },
            },
            cx,
        );
        self.schedule_proxy_generation(&media_path, cx);
        self.status = format!("imported {}", path.display()).into();
        cx.notify();
    }

    fn schedule_pool_proxies(&mut self, cx: &mut Context<Self>) {
        let paths: Vec<String> = self
            .project()
            .media_pool
            .iter()
            .map(|asset| asset.path.clone())
            .chain(
                self.project()
                    .tracks
                    .iter()
                    .flat_map(|track| track.clips.iter().map(|clip| clip.asset.path.clone())),
            )
            .collect();
        for path in paths {
            self.schedule_proxy_generation(&path, cx);
        }
    }

    /// Generate a lightweight editing proxy in the background for heavy
    /// media (the way CapCut/FCP keep 4K+ timelines fluid). Export keeps
    /// using the original; only preview decode picks the proxy up.
    fn schedule_proxy_generation(&mut self, path: &str, cx: &mut Context<Self>) {
        let Ok(info) = rustcut::media::probe_media_lenient(std::path::Path::new(path)) else {
            return;
        };
        if is_still_image_codec(info.video_codec.as_deref()) || info.video_codec.is_none() {
            return;
        }
        if info.width.unwrap_or(0) <= 1280 {
            return;
        }
        let cache = proxy_cache_path(path);
        if cache.exists() {
            self.attach_proxy(path, &cache, cx);
            return;
        }
        if self.proxy_pending.contains(path) {
            return;
        }
        self.proxy_pending.insert(path.to_string());
        let source = path.to_string();
        cx.spawn(async move |this, cx| {
            let cache = proxy_cache_path(&source);
            let cache_for_work = cache.clone();
            let source_for_work = source.clone();
            let ok = cx
                .background_executor()
                .spawn(async move {
                    std::process::Command::new("ffmpeg")
                        .args([
                            "-hide_banner", "-loglevel", "error", "-y",
                            "-i", &source_for_work,
                            "-vf", "scale=640:-2",
                            "-c:v", "libx264", "-preset", "ultrafast", "-crf", "30",
                            "-c:a", "aac", "-b:a", "64k",
                            cache_for_work.to_str().unwrap_or_default(),
                        ])
                        .status()
                        .map(|status| status.success())
                        .unwrap_or(false)
                })
                .await;
            this.update(cx, |this, cx| {
                this.proxy_pending.remove(&source);
                if ok && cache.exists() {
                    this.attach_proxy(&source, &cache, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Point pool assets and clips at a generated proxy. Not an undoable
    /// edit — proxies are a cache detail, not project content.
    fn attach_proxy(&mut self, source: &str, proxy: &std::path::Path, cx: &mut Context<Self>) {
        let proxy = proxy.to_string_lossy().into_owned();
        let project = self.engine.project_mut_for_batch();
        let mut touched = false;
        for asset in project.media_pool.iter_mut() {
            if asset.path == source && asset.proxy_path.is_none() {
                asset.proxy_path = Some(proxy.clone());
                touched = true;
            }
        }
        for track in project.tracks.iter_mut() {
            for clip in track.clips.iter_mut() {
                if clip.asset.path == source && clip.asset.proxy_path.is_none() {
                    clip.asset.proxy_path = Some(proxy.clone());
                    touched = true;
                }
            }
        }
        if touched {
            self.preview_at = -1.0;
            self.preview_cache.clear();
        self.render_generation += 1;
            self.preview_cache_order.clear();
            cx.notify();
        }
    }


    fn cycle_aspect(&mut self, cx: &mut Context<Self>) {
        let (w, h) = (self.project().canvas.width, self.project().canvas.height);
        let (nw, nh) = match (w, h) {
            (1280, 720) => (720, 1280),
            (720, 1280) => (1080, 1080),
            (1080, 1080) => (1080, 1350),
            _ => (1280, 720),
        };
        let bg = self.project().canvas.background.clone();
        self.execute(
            Command::SetCanvas {
                width: nw,
                height: nh,
                background: bg,
            },
            cx,
        );
        self.status = format!("canvas {}x{}", nw, nh).into();
    }

    fn toggle_compare(&mut self, cx: &mut Context<Self>) {
        self.compare_view = !self.compare_view;
        self.preview_cache.clear();
        self.render_generation += 1;
        self.preview_at = -1.0;
        self.render_preview_frame(cx);
    }

    /// One line of control-channel input → one studio action. This is the
    /// automation surface the verification harness drives end-to-end —
    /// every command here (`scrub`, `play`, `select`, `export`, `state`…)
    /// exists so the UI can be exercised without a display server injecting
    /// input events, and `state` dumps machine-checkable ground truth to
    /// stderr because pixels lie (frozen compositors) but state does not.
    fn handle_control_command(&mut self, line: &str, cx: &mut Context<Self>) {
        let mut parts = line.split_whitespace();
        let Some(command) = parts.next() else {
            return;
        };
        match command {
            "play" => self.start_playback(cx),
            "pause" => self.playing = false,
            "toggle" => self.toggle_playback(cx),
            "clearselection" => {
                self.selected_clip = None;
                self.multi_selection.clear();
                cx.notify();
            }
            "exportdialog" => {
                self.show_export = !self.show_export;
                cx.notify();
            }
            "aspect" => {
                self.cycle_aspect(cx);
            }
            "guide" => {
                self.guide_mode = (self.guide_mode + 1) % 4;
                self.status = format!(
                    "guides: {}",
                    match self.guide_mode {
                        1 => "thirds",
                        2 => "thirds + center",
                        3 => "vertical platform safe zones",
                        _ => "off",
                    }
                )
                .into();
                cx.notify();
            }
            "scrub" => {
                if let Some(time) = parts.next().and_then(|v| v.parse::<f64>().ok()) {
                    self.scrub_to(time, cx);
                }
            }
            "split" => self.split_at_playhead(cx),
            "undo" => {
                if self.engine.undo() {
                    self.preview_at = -1.0;
                    self.preview_cache.clear();
        self.render_generation += 1;
                    self.preview_cache_order.clear();
                    self.render_preview_frame(cx);
                }
            }
            "redo" => {
                if self.engine.redo() {
                    self.preview_at = -1.0;
                    self.preview_cache.clear();
        self.render_generation += 1;
                    self.preview_cache_order.clear();
                    self.render_preview_frame(cx);
                }
            }
            "save" => self.save_project(cx),
            "loop" => {
                self.loop_playback = !self.loop_playback;
                cx.notify();
            }
            "export" => self.export_project_headless(cx),
            "cancelexport" => self.cancel_export(cx),
            "fmt" => {
                if let Some(format) = parts.next() {
                    self.export_format = format.into();
                    cx.notify();
                }
            }
            "exportfmt" => {
                if let Some(fmt) = parts.next() {
                    self.export_format = fmt.to_string();
                }
            }
            "zoomin" => self.px_per_second = (self.px_per_second * 1.25).min(400.0),
            "scroll" => {
                if let Some(delta) = parts.next().and_then(|v| v.parse::<f32>().ok()) {
                    self.timeline_scroll = (self.timeline_scroll + delta).max(0.0);
                }
            }
            "zoomout" => self.px_per_second = (self.px_per_second / 1.25).max(10.0),
            "zoomfit" => self.zoom_timeline_to_fit(),
            "cutfillers" => self.cut_fillers_selected(cx),
            "reframe" => self.auto_reframe_selected(cx),
            "compare" => {
                self.toggle_compare(cx);
            }
            "recordscreen" => self.toggle_screen_recording(cx),
            "importurl" => {
                if let Some(url) = parts.next() {
                    self.import_to_pool(&std::path::PathBuf::from(url), cx);
                }
            }
            "select" => {
                if let Some(time) = parts.next().and_then(|v| v.parse::<f64>().ok()) {
                    // prefer the topmost visual clip at this time; audio
                    // clips span the whole timeline and would shadow everything
                    let mut found = None;
                    for want_audio in [false, true] {
                        if found.is_some() {
                            break;
                        }
                        'tracks: for track in self.project().tracks.iter().rev() {
                            let is_audio = track.kind == rustcut::model::TrackKind::Audio;
                            if is_audio != want_audio {
                                continue;
                            }
                            for clip in &track.clips {
                                if time >= clip.timeline_start
                                    && time < clip.timeline_start + clip.duration
                                {
                                    found = Some(clip.id.clone());
                                    break 'tracks;
                                }
                            }
                        }
                    }
                    self.selected_clip = found.clone();
                    if let Some(id) = found {
                        self.multi_selection = vec![id];
                        self.expand_selection_with_groups();
                    }
                }
            }
            "words" => {
                if let Some(clip_id) = self.selected_clip.clone() {
                    self.transcribe_clip_mode(&clip_id, true, cx);
                }
            }
            "mcsync" => {
                self.multicam_sync_selected(cx);
            }
            "mcgroup" => {
                self.multicam_group_selected(cx);
            }
            "mccut" => {
                let angle = parts.next().and_then(|a| a.parse::<usize>().ok()).unwrap_or(1);
                self.multicam_cut(angle, cx);
            }
            "track" => {
                self.start_motion_tracking(cx);
            }
            "social" => {
                self.insert_social_hook_template(cx);
            }
            "loudness" => {
                self.measure_project_loudness(cx);
            }
            "animate" => {
                if let Some(preset_name) = parts.next()
                    && let Some(clip_id) = self.selected_clip.clone()
                    && let Some(preset) = rustcut::commands::ClipAnimationPreset::from_name(preset_name)
                {
                    self.execute(
                        Command::ApplyClipAnimation { clip_id, preset },
                        cx,
                    );
                }
            }
            "rippletrimstart" => self.ripple_trim_to_playhead(true, cx),
            "rippletrimend" => self.ripple_trim_to_playhead(false, cx),
            "prevedit" => self.jump_to_edit_point(false, cx),
            "nextedit" => self.jump_to_edit_point(true, cx),
            "snaptoggle" => {
                self.snapping_enabled = !self.snapping_enabled;
                cx.notify();
            }
            "help" => {
                self.show_help = !self.show_help;
                cx.notify();
            }
            "settings" => {
                self.show_settings = !self.show_settings;
                cx.notify();
            }
            "grid" => {
                self.arrange_selected_grid(cx);
            }
            "normalize" => {
                self.normalize_selected_audio(cx);
            }
            "kenburns" => {
                let variant = parts.next().unwrap_or("in").to_string();
                self.apply_ken_burns(&variant, cx);
            }
            "whitebalance" => {
                self.auto_white_balance_selected(cx);
            }
            "scenes" => {
                self.auto_split_at_scenes(cx);
            }
            "beats" => {
                self.detect_beats_to_markers(cx);
            }
            "detach" => {
                self.detach_selected_audio(cx);
            }
            "cutsilence" => {
                self.cut_silence_selected(cx);
            }
            "removebg" => {
                self.remove_background_selected(cx);
            }
            "cover" => {
                let time = self.playhead;
                self.execute(Command::SetCoverTime { cover_time: Some(time) }, cx);
            }
            "coverclear" => {
                self.execute(Command::SetCoverTime { cover_time: None }, cx);
            }
            "captionsexport" => {
                let output = parts.next().unwrap_or("/tmp/studio-captions.srt");
                let mut captions: Vec<rustcut::captions::Caption> = self
                    .project()
                    .tracks
                    .iter()
                    .filter(|track| track.kind == rustcut::model::TrackKind::Text)
                    .flat_map(|track| track.clips.iter())
                    .filter_map(|clip| {
                        clip.text_content.as_ref().map(|text| rustcut::captions::Caption {
                            start: clip.timeline_start,
                            end: clip.end(),
                            text: text.clone(),
                        })
                    })
                    .collect();
                captions.sort_by(|left, right| left.start.total_cmp(&right.start));
                if captions.is_empty() {
                    self.status = "no text captions to export".into();
                } else {
                    let contents = if output.ends_with(".vtt") {
                        rustcut::captions::write_vtt(&captions)
                    } else if output.ends_with(".ass") || output.ends_with(".ssa") {
                        rustcut::captions::write_ass(&captions)
                    } else {
                        rustcut::captions::write_srt(&captions)
                    };
                    self.status = match std::fs::write(output, contents) {
                        Ok(()) => format!("exported {} captions", captions.len()).into(),
                        Err(error) => format!("caption export failed: {error}").into(),
                    };
                }
                cx.notify();
            }
            "faceblur" => {
                self.start_face_blur(cx);
            }
            "trackplanar" => {
                self.start_planar_tracking(cx);
            }
            "trackface" => {
                self.start_motion_tracking_mode(true, cx);
            }
            "compound" => {
                // headless variant: writes next to the project with a fixed
                // name instead of prompting, so the control channel and
                // tests can drive it
                let ids: Vec<String> = if self.multi_selection.len() > 1 {
                    self.multi_selection.clone()
                } else {
                    match self.selected_clip.clone() {
                        Some(id) => vec![id],
                        None => vec![],
                    }
                };
                let project = self.project().clone();
                let mut selected = Vec::new();
                for id in &ids {
                    if let Some((track, clip)) = project.find_clip(id) {
                        selected.push((track.clone(), clip.clone()));
                    }
                }
                if !selected.is_empty() {
                    selected.sort_by(|l, r| l.1.timeline_start.total_cmp(&r.1.timeline_start));
                    let first_start = selected
                        .iter()
                        .map(|(_, c)| c.timeline_start)
                        .fold(f64::INFINITY, f64::min);
                    let last_end = selected
                        .iter()
                        .map(|(_, c)| c.end())
                        .fold(0.0, f64::max);
                    let span = (last_end - first_start).max(0.001);
                    let path = self
                        .project_path
                        .as_ref()
                        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                        .unwrap_or_else(std::env::temp_dir)
                        .join(format!("{}.compound.json", selected[0].1.id));
                    self.compound_to_path(&selected, &project, first_start, span, &path, cx);
                }
            }
            "tts" => {
                // synthesize the selected text clip's content to speech
                if let Some(clip_id) = self.selected_clip.clone() {
                    self.tts_clip(&clip_id, cx);
                }
            }
            "slip" => {
                if let Some(frames) = parts.next().and_then(|v| v.parse::<f64>().ok()) {
                    self.slip_selected(frames / self.project().frame_rate.max(1.0), cx);
                }
            }
            "ctrlselect" => {
                if let Some(time) = parts.next().and_then(|v| v.parse::<f64>().ok()) {
                    // prefer the topmost visual clip at this time; audio
                    // clips span the whole timeline and would shadow everything
                    let mut found = None;
                    for want_audio in [false, true] {
                        if found.is_some() {
                            break;
                        }
                        'tracks: for track in self.project().tracks.iter().rev() {
                            let is_audio = track.kind == rustcut::model::TrackKind::Audio;
                            if is_audio != want_audio {
                                continue;
                            }
                            for clip in &track.clips {
                                if time >= clip.timeline_start
                                    && time < clip.timeline_start + clip.duration
                                {
                                    found = Some(clip.id.clone());
                                    break 'tracks;
                                }
                            }
                        }
                    }
                    if let Some(id) = found {
                        if !self.multi_selection.iter().any(|x| x == &id) {
                            self.multi_selection.push(id.clone());
                        }
                        self.selected_clip = Some(id);
                        self.expand_selection_with_groups();
                    }
                }
            }
            "trim" => {
                if let (Some(clip_id), Some(start), Some(end)) = (
                    self.selected_clip.clone(),
                    parts.next().and_then(|v| v.parse::<f64>().ok()),
                    parts.next().and_then(|v| v.parse::<f64>().ok()),
                ) {
                    self.execute(
                        Command::TrimClip {
                            clip_id,
                            new_timeline_start: start,
                            new_end: end,
                        },
                        cx,
                    );
                }
            }
            "transition" => {
                let kind_name = parts.next().unwrap_or("dissolve");
                if let Some(clip_id) = self.selected_clip.clone() {
                    let kind = rustcut::model::TransitionKind::from_name(
                        &kind_name.replace(' ', "_"),
                    )
                    .unwrap_or(rustcut::model::TransitionKind::Dissolve);
                    self.execute(
                        Command::SetTransitionOut {
                            clip_id,
                            transition: Some(rustcut::model::Transition {
                                id: format!("tr-{}", uuid_like()),
                                kind,
                                duration: 1.0,
                                alignment: rustcut::model::TransitionAlignment::Center,
                            }),
                        },
                        cx,
                    );
                }
            }
            "copy" => self.copy_selection(),
            "paste" => self.paste_at_playhead(cx),
            "rippledelete" => {
                if let Some(clip_id) = self.selected_clip.clone() {
                    self.execute(Command::RippleDeleteClip { clip_id }, cx);
                    self.selected_clip = None;
                }
            }
            "marker" => {
                self.execute(
                    Command::AddMarker {
                        marker: rustcut::model::Marker {
                            id: format!("mk-{}", uuid_like()),
                            name: "marker".into(),
                            time: self.playhead,
                            color: "#ffcc00".into(),
                        },
                    },
                    cx,
                );
            }
            "keyframe" => {
                if let Some(clip_id) = self.selected_clip.clone() {
                    let property = parts.next().unwrap_or("opacity").to_string();
                    self.toggle_keyframe_at_playhead(&clip_id, &property, cx);
                }
            }
            "addtrack" => {
                let kind = match parts.next() {
                    Some("audio") => rustcut::model::TrackKind::Audio,
                    _ => rustcut::model::TrackKind::Video,
                };
                self.add_track(kind, cx);
            }
            "addtext" => self.add_text_at_playhead(cx),
            "addadjust" => self.add_adjustment_at_playhead(cx),
            "addadj" => self.add_adjustment_at_playhead(cx),
            "effect" => {
                if let Some(clip_id) = self.selected_clip.clone() {
                    let name = parts.next().unwrap_or("compressor").to_string();
                    let kinds = rustcut::model::EffectKind::all_video()
                        .into_iter()
                        .chain(rustcut::model::EffectKind::all_audio())
                        .collect::<Vec<_>>();
                    if let Some(kind) = kinds.into_iter().find(|k| k.name() == name || format!("{:?}", k).to_lowercase() == name) {
                        if let Some((_, clip)) = self.project().find_clip(&clip_id).map(|(t, c)| (t.clone(), c.clone())) {
                            let mut effects = clip.effects.clone();
                            let params = rustcut::model::Effect::default_params(&kind);
                            effects.push(rustcut::model::Effect {
                                id: format!("fx-{}", uuid_simple()),
                                kind,
                                enabled: true,
                                params,
                            });
                            self.execute(Command::SetEffects { clip_id, effects }, cx);
                        }
                    } else {
                        self.status = format!("unknown effect: {name}").into();
                        cx.notify();
                    }
                }
            }
            "duplicate" => self.duplicate_selected(cx),
            "nudge" => {
                let frames: f64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(1.0);
                self.nudge_selected(frames / self.project().frame_rate.max(1.0), cx);
            }
            "nextmarker" => self.jump_marker(true, cx),
            "markin" => {
                self.export_in = Some(self.playhead);
                cx.notify();
            }
            "markout" => {
                self.export_out = Some(self.playhead);
                cx.notify();
            }
            "clearrange" => {
                self.export_in = None;
                self.export_out = None;
                cx.notify();
            }
            "newproject" => self.new_project(cx),
            "import" => {
                if let Some(path) = parts.next() {
                    self.import_to_pool(&std::path::PathBuf::from(path), cx);
                }
            }
            "addmedia" => {
                if let Some(path) = parts.next() {
                    let media_type = self
                        .project()
                        .media_pool
                        .iter()
                        .find(|a| a.path == path)
                        .map(|a| a.media_type)
                        .unwrap_or(rustcut::model::AssetType::Video);
                    self.add_media_at_playhead(path, media_type, cx);
                }
            }
            "poolstate" => {
                let pool: Vec<String> = self
                    .project()
                    .media_pool
                    .iter()
                    .map(|a| a.path.clone())
                    .collect();
                eprintln!("pool: {:?}", pool);
            }
            "open" => {
                if let Some(path) = parts.next() {
                    match load_project_recovering(std::path::Path::new(path)) {
                        Ok((project, recovered)) => {
                            drop((project, recovered));
                            self.open_project_path(path, cx);
                        }
                        Err(error) => self.status = format!("open failed: {error}").into(),
                    }
                    cx.notify();
                }
            }
            "fade" => {
                if let Some(clip_id) = self.selected_clip.clone() {
                    let fade_in = parts.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.5);
                    let fade_out = parts.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.5);
                    self.execute(Command::ApplyAudioFades { clip_id, fade_in, fade_out }, cx);
                }
            }
            "settext" => {
                if let Some(clip_id) = self.selected_clip.clone() {
                    let is_text = self
                        .project()
                        .find_clip(&clip_id)
                        .is_some_and(|(_, c)| c.text_content.is_some());
                    let text = parts.collect::<Vec<_>>().join(" ");
                    if is_text && !text.is_empty() {
                        self.execute(Command::SetTextContent { clip_id, text }, cx);
                    } else if !is_text {
                        self.status = "selected clip is not a text clip".into();
                        cx.notify();
                    }
                }
            }
            "fontsize" => {
                if let (Some(clip_id), Some(delta)) = (
                    self.selected_clip.clone(),
                    parts.next().and_then(|v| v.parse::<f64>().ok()),
                ) {
                    self.step_font_size(&clip_id, delta, cx);
                }
            }
            "speed" => {
                if let (Some(clip_id), Some(speed)) = (
                    self.selected_clip.clone(),
                    parts.next().and_then(|v| v.parse::<f64>().ok()),
                )
                    && (0.1..=10.0).contains(&speed) {
                        self.execute(Command::SetSpeed { clip_id, speed }, cx);
                    }
            }
            "trd" => {
                if let (Some(clip_id), Some(duration)) = (
                    self.selected_clip.clone(),
                    parts.next().and_then(|v| v.parse::<f64>().ok()),
                ) {
                    let current = self
                        .project()
                        .find_clip(&clip_id)
                        .and_then(|(_, clip)| clip.transition_out.clone());
                    if let Some(mut tr) = current {
                        tr.duration = duration.clamp(0.2, 5.0);
                        self.execute(
                            Command::SetTransitionOut {
                                clip_id,
                                transition: Some(tr),
                            },
                            cx,
                        );
                    }
                }
            }
            "contextmenu" => {
                if let Some(clip_id) = self.selected_clip.clone() {
                    self.context_menu = Some((600.0, 400.0, clip_id));
                    cx.notify();
                }
            }
            "exportformat" => {
                if let Some(format) = parts.next()
                    && matches!(format, "mp4" | "webm" | "gif" | "mov" | "mp3" | "wav" | "png") {
                        self.export_format = format.into();
                        cx.notify();
                    }
            }
            "exportq" => {
                if let Some(q) = parts.next().and_then(|v| v.parse::<usize>().ok()) {
                    self.export_quality = q.min(2);
                }
                if let Some(s) = parts.next().and_then(|v| v.parse::<usize>().ok()) {
                    self.export_size = s.min(3);
                }
            }
            "ducktrack" => {
                if let (Some(index), Some(amount)) = (
                    parts.next().and_then(|v| v.parse::<usize>().ok()),
                    parts.next().and_then(|v| v.parse::<f64>().ok()),
                )
                    && let Some(track) = self.project().tracks.get(index) {
                        let track_id = track.id.clone();
                        self.execute(Command::SetTrackDucking { track_id, amount }, cx);
                    }
            }
            "locktrack" => {
                let index: usize = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                if let Some(track) = self.project().tracks.get(index) {
                    let track_id = track.id.clone();
                    let locked = !track.locked;
                    self.execute(Command::SetTrackLocked { track_id, locked }, cx);
                }
            }
            "rate" => {
                if let Some(r) = parts.next().and_then(|v| v.parse::<f64>().ok()) {
                    self.playback_rate = if r < 0.0 {
                        r.clamp(-4.0, -0.25)
                    } else {
                        r.clamp(0.25, 4.0)
                    };
                    cx.notify();
                }
            }
            "setprop" => {
                if let Some(clip_id) = self.selected_clip.clone() {
                    let property = parts.next().unwrap_or("opacity").to_string();
                    let value: f64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(1.0);
                    if !self.write_property(&clip_id, &property, value, cx) {
                        // no keyframe at the playhead — write the static value
                        // instead of rejecting, matching what a user means by
                        // "set this property"
                        let canonical = canonical_keyframe_property(&property);
                        if let Some((_, clip)) = self.project().find_clip(&clip_id).map(|(t, c)| (t, c.clone())) {
                            let mut transform = clip.transform.clone();
                            let mut wrote_static = true;
                            match canonical {
                                "transform.x" => transform.x = value,
                                "transform.y" => transform.y = value,
                                "transform.scale_x" | "transform.scale" => {
                                    transform.scale_x = value.max(0.01);
                                    transform.scale_y = value.max(0.01);
                                }
                                "transform.scale_y" => transform.scale_y = value.max(0.01),
                                "transform.rotation_degrees" | "transform.rotation" => {
                                    transform.rotation_degrees = value
                                }
                                _ => wrote_static = false,
                            }
                            if wrote_static {
                                self.execute(Command::SetTransform { clip_id: clip_id.clone(), transform }, cx);
                            } else if canonical == "opacity" {
                                self.execute(Command::SetOpacity { clip_id: clip_id.clone(), opacity: value.clamp(0.0, 1.0) }, cx);
                            } else if canonical == "volume" {
                                self.execute(Command::SetVolume { clip_id: clip_id.clone(), volume: value.clamp(0.0, 2.0) }, cx);
                            } else if canonical == "pan" {
                                self.execute(Command::SetPan { clip_id: clip_id.clone(), pan: value.clamp(-1.0, 1.0) }, cx);
                            } else {
                                self.status = format!("no keyframe for {property} at playhead").into();
                                cx.notify();
                            }
                        }
                    }
                }
            }
            "dumpkf" => {
                if let Some(clip_id) = self.selected_clip.clone()
                    && let Some((_, clip)) = self.project().find_clip(&clip_id) {
                        for track in &clip.keyframes {
                            let points: Vec<String> = track
                                .points
                                .iter()
                                .map(|p| format!("{:.2}={:.2}", p.time, p.value))
                                .collect();
                            eprintln!("kf {}: {}", track.property, points.join(" "));
                        }
                    }
            }
            "captions" => {
                let path = parts.next().unwrap_or("/tmp/test.srt");
                self.add_caption_track(std::path::Path::new(path), cx);
            }
            "reverse" => {
                if let Some(clip_id) = self.selected_clip.clone()
                    && let Some((_, clip)) = self.project().find_clip(&clip_id).map(|(t, c)| (t, c.clone())) {
                        self.execute(Command::SetReverse { clip_id, reverse: !clip.reverse }, cx);
                    }
            }
            "freeze" => {
                // freeze at the playhead position inside the selected clip;
                // toggling: a second freeze clears it
                if let Some(clip_id) = self.selected_clip.clone()
                    && let Some((_, clip)) = self.project().find_clip(&clip_id).map(|(t, c)| (t, c.clone())) {
                        let local = (self.playhead - clip.timeline_start).clamp(0.0, clip.duration);
                        let freeze = if clip.freeze_frame.is_some() { None } else { Some(local) };
                        self.execute(Command::SetFreezeFrame { clip_id, freeze_frame: freeze }, cx);
                        self.status = if freeze.is_some() {
                            format!("freeze frame at {:.2}s", local).into()
                        } else {
                            "freeze cleared".into()
                        };
                    }
            }
            "delete" => {
                let targets: Vec<String> = if self.multi_selection.len() > 1 {
                    self.multi_selection.clone()
                } else {
                    self.selected_clip.clone().into_iter().collect()
                };
                if targets.len() == 1 {
                    self.execute(
                        Command::RemoveClip {
                            clip_id: targets[0].clone(),
                        },
                        cx,
                    );
                } else if !targets.is_empty() {
                    self.execute(
                        Command::Batch {
                            commands: targets
                                .into_iter()
                                .map(|clip_id| Command::RemoveClip { clip_id })
                                .collect(),
                        },
                        cx,
                    );
                }
                self.selected_clip = None;
                self.multi_selection.clear();
            }
            "state" => {
                eprintln!(
                    "studio state: playhead={:.3} playing={} compare={} selected={:?} clips={} tracks={} sel_start={} multisel={}",
                    self.playhead,
                    self.playing,
                    self.compare_view,
                    self.selected_clip,
                    self.project().tracks.iter().map(|t| t.clips.len()).sum::<usize>(),
                    self.project().tracks.len(),
                    self.selected_clip
                        .as_deref()
                        .and_then(|id| self.project().find_clip(id))
                        .map(|(_, c)| format!("{:.3}", c.timeline_start))
                        .unwrap_or_else(|| "-".into()),
                    self.multi_selection.len(),
                );
                eprintln!(
                    "preview debug: panel={:?} img={:?} win={}x{}",
                    self.preview_bounds.map(|b| (f32::from(b.size.width) as i32, f32::from(b.size.height) as i32, f32::from(b.origin.x) as i32, f32::from(b.origin.y) as i32)),
                    self.preview_img_bounds.map(|b| (f32::from(b.size.width) as i32, f32::from(b.size.height) as i32, f32::from(b.origin.x) as i32, f32::from(b.origin.y) as i32)),
                    self.window_width as i32,
                    self.window_height as i32,
                );
                let selected_effects = self
                    .selected_clip
                    .as_deref()
                    .and_then(|id| self.project().find_clip(id))
                    .map(|(_, clip)| {
                        clip.effects
                            .iter()
                            .map(|effect| format!("{:?}", effect.kind))
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                    .unwrap_or_else(|| "-".into());
                eprintln!(
                    "selection debug: effects={} cover={:?} status={}",
                    selected_effects,
                    self.project().cover_time,
                    self.status,
                );
            }
            _ => {}
        }
        cx.notify();
    }

    fn step_font_size(&mut self, clip_id: &str, delta: f64, cx: &mut Context<Self>) {
        if let Some((_, clip)) = self.project().find_clip(clip_id).map(|(t, c)| (t, c.clone()))
            && let Some(mut style) = clip.text_style.clone() {
                style.font_size = (style.font_size + delta).max(8.0);
                self.execute(
                    Command::SetTextStyle {
                        clip_id: clip_id.to_string(),
                        style,
                    },
                    cx,
                );
            }
    }

    fn audio_mix_path() -> PathBuf {
        std::env::temp_dir().join("rustcut-studio-audiomix.wav")
    }

    fn start_audio(&mut self) {
        self.stop_audio();
        if !self.audio_mix_ready {
            return;
        }
        let path = Self::audio_mix_path();
        if let Ok(playback) = rustcut::audio_playback::AudioPlayback::start(path, self.playhead) {
            playback.set_speed(self.playback_rate as f32);
            self.audio_playback = Some(playback);
            self.audio_retry_after = None;
        } else {
            // Headless machines and VMs often have no audio device. Without
            // a backoff every 33ms heartbeat reinitializes ALSA/PulseAudio,
            // which is both noisy and measurably expensive during playback.
            self.audio_retry_after =
                Some(std::time::Instant::now() + Duration::from_secs(2));
        }
    }

    fn stop_audio(&mut self) {
        if let Some(playback) = self.audio_playback.take() {
            playback.stop();
        }
    }

    fn rebuild_audio_mix(&mut self, cx: &mut Context<Self>) {
        if !self.audio_mix_dirty {
            return;
        }
        self.audio_mix_dirty = false;
        let project = self.project().clone();
        let output = Self::audio_mix_path();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    rustcut::audio::export_audio_mix(&project, &output, "wav", "192k")
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                })
                .await;
            this.update(cx, |this, cx| {
                if result.is_ok() {
                    this.audio_mix_ready = true;
                    if this.playing && this.audio_playback.is_none() {
                        this.start_audio();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        let Some(clip_id) = self.selected_clip.clone() else { return };
        let Some((_, clip)) = self.project().find_clip(&clip_id).map(|(t, c)| (t.clone(), c.clone())) else {
            return;
        };
        let mut copy = clip.clone();
        copy.id = format!("clip-{}", uuid_simple());
        copy.transition_out = None;
        let Some(track) = self
            .project()
            .tracks
            .iter()
            .find(|t| t.clips.iter().any(|c| c.id == clip_id))
        else {
            return;
        };
        copy.timeline_start = free_slot_on_track(track, clip.end(), clip.duration);
        let track_id = track.id.clone();
        let new_id = copy.id.clone();
        self.execute(Command::AddClip { track_id, clip: copy }, cx);
        if self.project().find_clip(&new_id).is_some() {
            self.selected_clip = Some(new_id);
        }
    }

    fn nudge_selected(&mut self, delta: f64, cx: &mut Context<Self>) {
        let Some(clip_id) = self.selected_clip.clone() else { return };
        let Some((_, clip)) = self.project().find_clip(&clip_id).map(|(t, c)| (t.clone(), c.clone())) else {
            return;
        };
        let track_id = clip_track(self, &clip_id);
        let new_start = (clip.timeline_start + delta).max(0.0);
        self.execute(
            Command::MoveClip {
                clip_id,
                target_track_id: track_id,
                new_start,
            },
            cx,
        );
    }

    fn slip_selected(&mut self, delta: f64, cx: &mut Context<Self>) {
        // pro-NLE slip: shift the source window inside a fixed timeline
        // span — the clip stays put, its content moves (alt+arrows)
        let Some(clip_id) = self.selected_clip.clone() else { return };
        self.execute(Command::SlipClip { clip_id, source_delta: delta }, cx);
    }

    fn jump_marker(&mut self, forward: bool, cx: &mut Context<Self>) {
        let mut times: Vec<f64> = self.project().markers.iter().map(|m| m.time).collect();
        times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let epsilon = 0.001;
        let target = if forward {
            times.iter().copied().find(|t| *t > self.playhead + epsilon)
        } else {
            times.iter().copied().rev().find(|t| *t < self.playhead - epsilon)
        };
        if let Some(time) = target {
            self.scrub_to(time, cx);
        }
    }

    fn add_text_at_playhead(&mut self, cx: &mut Context<Self>) {
        // Prefer the topmost video/title track; create one if none exists.
        // Topmost text/video track with no clip under the playhead wins;
        // otherwise create a fresh text track so the add never fails.
        let playhead = self.playhead;
        let track_id = self
            .project()
            .tracks
            .iter()
            .rev()
            .find(|t| {
                matches!(t.kind, rustcut::model::TrackKind::Text | rustcut::model::TrackKind::Video)
                    && !t.clips.iter().any(|c| {
                        playhead >= c.timeline_start && playhead < c.timeline_start + c.duration
                    })
            })
            .map(|t| t.id.clone());
        let track_id = match track_id {
            Some(id) => id,
            None => {
                self.add_track(rustcut::model::TrackKind::Text, cx);
                match self.project().tracks.last() {
                    Some(t) => t.id.clone(),
                    None => return,
                }
            }
        };
        let clip = rustcut::model::Clip::new_text(
            format!("clip-{}", uuid_simple()),
            "Title text",
            self.playhead,
            3.0,
        );
        let clip_id = clip.id.clone();
        self.execute(Command::AddClip { track_id, clip }, cx);
        self.selected_clip = Some(clip_id);
        cx.notify();
    }

    /// CapCut-style adjustment layer: a generated clip whose effects apply
    /// to everything beneath it. Lands on the topmost free visual track at
    /// the playhead; effects are then added through the inspector palette.
    fn add_adjustment_at_playhead(&mut self, cx: &mut Context<Self>) {
        let playhead = self.playhead;
        let track_id = self
            .project()
            .tracks
            .iter()
            .rev()
            .find(|t| {
                matches!(
                    t.kind,
                    rustcut::model::TrackKind::Adjustment
                        | rustcut::model::TrackKind::Video
                        | rustcut::model::TrackKind::Text
                ) && !t.clips.iter().any(|c| {
                    playhead >= c.timeline_start && playhead < c.timeline_start + c.duration
                })
            })
            .map(|t| t.id.clone());
        let track_id = match track_id {
            Some(id) => id,
            None => {
                self.add_track(rustcut::model::TrackKind::Adjustment, cx);
                match self.project().tracks.last() {
                    Some(t) => t.id.clone(),
                    None => return,
                }
            }
        };
        let mut clip = rustcut::model::Clip::new_media(
            format!("clip-{}", uuid_simple()),
            "",
            rustcut::model::AssetType::Generated,
            playhead,
            3.0,
        );
        clip.name = "Adjustment".into();
        let clip_id = clip.id.clone();
        self.execute(Command::AddClip { track_id, clip }, cx);
        self.selected_clip = Some(clip_id);
        self.status = "adjustment layer added — add effects in the inspector".into();
        cx.notify();
    }

    fn close_gap_at_playhead(&mut self, cx: &mut Context<Self>) {
        let time = self.playhead;
        let mut target = None;
        for track in &self.project().tracks {
            let mut intervals: Vec<(f64, f64)> = track
                .clips
                .iter()
                .map(|clip| (clip.timeline_start, clip.timeline_start + clip.duration))
                .collect();
            intervals.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            let mut cursor = 0.0_f64;
            for (start, end) in &intervals {
                if *start > cursor + 0.001 && time >= cursor - 0.001 && time < *start {
                    target = Some((track.id.clone(), (cursor + start) / 2.0));
                    break;
                }
                cursor = cursor.max(*end);
            }
            if target.is_some() {
                break;
            }
        }
        if let Some((track_id, at)) = target {
            self.execute(Command::CloseGap { track_id, at }, cx);
        } else {
            self.status = "no gap at playhead".into();
            cx.notify();
        }
    }

    fn finish_marquee_selection(&mut self, cx: &mut Context<Self>) {
        if let Some((x0, y0, x1, y1)) = self.marquee.take() {
            self.press_pos = None;
            // Select every clip whose rectangle intersects the rubber band.
            // Mouse-up often never reaches children inside overflow_y_scroll,
            // so both the rows handler and the root bubble handler call this.
            if let Some(bounds) = self.timeline_bounds {
                let bx: f32 = bounds.origin.x.into();
                let by: f32 = bounds.origin.y.into();
                let (lx0, lx1) = ((x0 - bx).min(x1 - bx), (x0 - bx).max(x1 - bx));
                let (ly0, ly1) = ((y0 - by).min(y1 - by), (y0 - by).max(y1 - by));
                let t0 = ((lx0 + self.timeline_scroll) / self.px_per_second) as f64;
                let t1 = ((lx1 + self.timeline_scroll) / self.px_per_second) as f64;
                let row0 = (ly0 / 44.0).floor().max(0.0) as usize;
                let row1 = (ly1 / 44.0).floor().max(0.0) as usize;
                let mut picked = Vec::new();
                for (track_index, track) in self.project().tracks.iter().enumerate() {
                    if track_index < row0.min(row1) || track_index > row0.max(row1) {
                        continue;
                    }
                    for clip in &track.clips {
                        let clip_start = clip.timeline_start;
                        let clip_end = clip.timeline_start + clip.duration;
                        if clip_start < t1 && clip_end > t0 {
                            picked.push(clip.id.clone());
                        }
                    }
                }
                if !picked.is_empty() {
                    self.multi_selection = picked.clone();
                    self.selected_clip = picked.first().cloned();
                    self.status = format!("{} clips selected", picked.len()).into();
                } else {
                    self.multi_selection.clear();
                    self.selected_clip = None;
                }
            }
            cx.notify();
        }
    }

    fn new_project(&mut self, cx: &mut Context<Self>) {
        // discarding a dirty project needs a second click within three
        // seconds — every other NLE blocks this behind a modal, the
        // double-click pattern gives the same protection without one
        if self.dirty_since.is_some() {
            let confirmed = self
                .new_project_confirm_until
                .is_some_and(|deadline| std::time::Instant::now() < deadline);
            if !confirmed {
                self.new_project_confirm_until =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(3));
                self.status = "unsaved changes — click New again within 3s to discard".into();
                cx.notify();
                return;
            }
        }
        self.new_project_confirm_until = None;
        let project = blank_project();
        self.close_transient_ui();
        self.engine = CommandEngine::new(project);
        self.export_in = None;
        self.export_out = None;
        self.project_path = None;
        self.selected_clip = None;
        self.multi_selection.clear();
        self.playhead = 0.0;
        self.playing = false;
        self.preview_at = -1.0;
        self.preview_cache.clear();
        self.render_generation += 1;
        self.preview_cache_order.clear();
        self.preview = None;
        self.waveforms.clear();
        self.audio_mix_dirty = true;
        self.audio_mix_ready = false;
        self.status = "new project — import media to start".into();
        cx.notify();
    }

    fn add_track(&mut self, kind: rustcut::model::TrackKind, cx: &mut Context<Self>) {
        let label = match kind {
            rustcut::model::TrackKind::Video => "video",
            rustcut::model::TrackKind::Audio => "audio",
            _ => "track",
        };
        let count = self.project().tracks.len();
        self.execute(
            Command::AddTrack {
                track: rustcut::model::Track {
                    id: format!("track-{}", uuid_like()),
                    name: format!("{} {}", label, count + 1),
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
            },
            cx,
        );
    }

    // When a keyframe for the property sits at the playhead, property edits
    // write into the keyframe instead of the static base value — the CapCut
    // keyframe workflow: move playhead, diamond, adjust, repeat.
    fn write_property(&mut self, clip_id: &str, property: &str, value: f64, cx: &mut Context<Self>) -> bool {
        let Some((_, clip)) = self.project().find_clip(clip_id).map(|(t, c)| (t, c.clone())) else {
            return false;
        };
        let local_time = (self.playhead - clip.timeline_start).max(0.0);
        let canonical = canonical_keyframe_property(property);
        let mut keyframes = clip.keyframes.clone();
        let Some(track_index) = keyframes
            .iter()
            .position(|t| t.property == property || t.property == canonical)
        else {
            return false;
        };
        let Some(point_index) = keyframes[track_index]
            .points
            .iter()
            .position(|p| (p.time - local_time).abs() < 0.05)
        else {
            return false;
        };
        keyframes[track_index].points[point_index].value = value;
        let point_time = keyframes[track_index].points[point_index].time;
        if canonical == "transform.scale_x"
            && let Some(y_index) = keyframes
                .iter()
                .position(|t| t.property == "transform.scale_y")
                && let Some(yp) = keyframes[y_index]
                    .points
                    .iter_mut()
                    .find(|p| (p.time - point_time).abs() < 0.05)
                {
                    yp.value = value;
                }
        self.execute(
            Command::SetKeyframes {
                clip_id: clip_id.to_string(),
                keyframes,
            },
            cx,
        );
        true
    }

    fn step_transform(&mut self, clip_id: &str, field: &str, delta: f64, cx: &mut Context<Self>) {
        let Some((_, clip)) = self.project().find_clip(clip_id).map(|(t, c)| (t, c.clone())) else {
            return;
        };
        let kf_property = match field {
            "x" => Some(("transform.x", clip.transform.x)),
            "y" => Some(("transform.y", clip.transform.y)),
            "scale" => Some(("transform.scale_x", clip.transform.scale_x)),
            "rotation" => Some(("transform.rotation_degrees", clip.transform.rotation_degrees)),
            _ => None,
        };
        if let Some((property, current)) = kf_property {
            let new_value = if field == "scale" {
                (current + delta).max(0.05)
            } else {
                current + delta
            };
            if self.write_property(clip_id, property, new_value, cx) {
                return;
            }
        }
        let mut transform = clip.transform.clone();
        match field {
            "x" => transform.x += delta,
            "y" => transform.y += delta,
            "scale" => {
                transform.scale_x = (transform.scale_x + delta).max(0.05);
                transform.scale_y = (transform.scale_y + delta).max(0.05);
            }
            "rotation" => transform.rotation_degrees += delta,
            _ => {}
        }
        self.execute(
            Command::SetTransform {
                clip_id: clip_id.to_string(),
                transform,
            },
            cx,
        );
    }

    /// Adds or removes a keyframe exactly at the playhead for one
    /// clip property. Inserting samples the current evaluated value —
    /// the envelope shape is unchanged by the insertion itself, so the
    /// user sees no jump when they start animating a previously static
    /// property. Removal is nearest-keyframe within a half-frame window;
    /// anything looser ate adjacent keys on dense envelopes.
    fn toggle_keyframe_at_playhead(&mut self, clip_id: &str, ui_property: &str, cx: &mut Context<Self>) {
        let property = if ui_property.starts_with("effect.") {
            ui_property.to_string()
        } else {
            canonical_keyframe_property(ui_property).to_string()
        };
        let property = property.as_str();
        let Some((_, clip)) = self.project().find_clip(clip_id).map(|(t, c)| (t, c.clone())) else {
            return;
        };
        let local_time = (self.playhead - clip.timeline_start).max(0.0);
        if self.playhead < clip.timeline_start || self.playhead >= clip.end() {
            // without this the validation layer silently dropped the write
            // and the diamond appeared dead to the user
            self.status = "playhead is outside the clip — keyframes land inside it".into();
            cx.notify();
            return;
        }
        let mut keyframes = clip.keyframes.clone();
        let track_index = keyframes
            .iter()
            .position(|track| track.property == property);
        if let Some(index) = track_index {
            let points = &mut keyframes[index].points;
            if let Some(point_index) = points
                .iter()
                .position(|point| (point.time - local_time).abs() < 0.05)
            {
                points.remove(point_index);
                if points.is_empty() {
                    keyframes.remove(index);
                }
                // scale writes mirror into scale_y — removal must too, or
                // the orphaned mirror keeps animating on its own
                if property == "transform.scale_x"
                    && let Some(y_index) = keyframes
                        .iter()
                        .position(|t| t.property == "transform.scale_y")
                    {
                        keyframes[y_index]
                            .points
                            .retain(|p| (p.time - local_time).abs() >= 0.05);
                        if keyframes[y_index].points.is_empty() {
                            keyframes.remove(y_index);
                        }
                    }
                self.execute(
                    Command::SetKeyframes {
                        clip_id: clip_id.to_string(),
                        keyframes,
                    },
                    cx,
                );
                return;
            }
        }
        let effect_value = if property.starts_with("effect.") {
            let mut segments = property.splitn(3, '.');
            let _ = segments.next();
            let effect_name = segments.next().unwrap_or("");
            let parameter = segments.next().unwrap_or("");
            clip.effects.iter().find(|effect| {
                serde_json::to_value(&effect.kind)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .as_deref()
                    == Some(effect_name)
            }).and_then(|effect| effect.params.get(parameter).and_then(|v| v.as_f64()))
        } else {
            None
        };
        let value = match property {
            _ if property.starts_with("effect.") => effect_value.unwrap_or(1.0),
            "opacity" => clip.opacity,
            "transform.scale_x" => clip.transform.scale_x,
            "transform.x" => clip.transform.x,
            "transform.y" => clip.transform.y,
            "transform.rotation_degrees" => clip.transform.rotation_degrees,
            "speed" => clip.speed,
            "volume" => clip.volume,
            "pan" => clip.pan,
            _ => 1.0,
        };
        let point = rustcut::model::Keyframe {
            time: local_time,
            value,
            easing: rustcut::model::Easing::Linear,
            bezier: None,
        };
        let mirror_scale = property == "transform.scale_x";
        if let Some(index) = track_index {
            keyframes[index].points.push(point.clone());
            keyframes[index]
                .points
                .sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
        } else {
            keyframes.push(rustcut::model::KeyframeTrack {
                property: property.to_string(),
                points: vec![point.clone()],
            });
        }
        if mirror_scale {
            if let Some(index) = keyframes
                .iter()
                .position(|t| t.property == "transform.scale_y")
            {
                keyframes[index].points.push(point.clone());
                keyframes[index]
                    .points
                    .sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
            } else {
                keyframes.push(rustcut::model::KeyframeTrack {
                    property: "transform.scale_y".to_string(),
                    points: vec![point],
                });
            }
        }
        self.execute(
            Command::SetKeyframes {
                clip_id: clip_id.to_string(),
                keyframes,
            },
            cx,
        );
    }

    fn copy_selection(&mut self) {
        let mut entries: Vec<(String, rustcut::model::Clip)> = Vec::new();
        for clip_id in &self.multi_selection {
            if let Some((track, clip)) = self.project().find_clip(clip_id) {
                entries.push((track.id.clone(), clip.clone()));
            }
        }
        if entries.is_empty()
            && let Some(selected) = &self.selected_clip
                && let Some((track, clip)) = self.project().find_clip(selected) {
                    entries.push((track.id.clone(), clip.clone()));
                }
        entries.sort_by(|a, b| {
            a.1.timeline_start
                .partial_cmp(&b.1.timeline_start)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if !entries.is_empty() {
            self.clipboard = entries;
        }
    }

    fn paste_at_playhead(&mut self, cx: &mut Context<Self>) {
        if self.clipboard.is_empty() {
            self.status = "clipboard empty".into();
            cx.notify();
            return;
        };
        let entries = self.clipboard.clone();
        let base_start = entries
            .iter()
            .map(|(_, c)| c.timeline_start)
            .fold(f64::INFINITY, f64::min);
        let mut pasted = 0;
        for (source_track_id, template) in &entries {
            let track_still_has_source = self
                .project()
                .tracks
                .iter()
                .any(|t| &t.id == source_track_id);
            let track_id = if track_still_has_source {
                Some(source_track_id.clone())
            } else {
                self.project()
                    .tracks
                    .iter()
                    .find(|track| {
                        track.clips.first().map(|c| &c.asset.media_type)
                            == Some(&template.asset.media_type)
                    })
                    .map(|track| track.id.clone())
            };
            let Some(track_id) = track_id else { continue };
            let mut clip = template.clone();
            clip.id = format!("clip-{}", uuid_simple());
            let desired = (self.playhead + (template.timeline_start - base_start)).max(0.0);
            // like CapCut: when the exact paste position is occupied, the clip
            // slides to the first free slot instead of failing silently
            let collides = self
                .project()
                .tracks
                .iter()
                .find(|t| t.id == track_id)
                .is_some_and(|track| {
                    track.clips.iter().any(|c| {
                        c.timeline_start < desired + clip.duration && c.end() > desired
                    })
                });
            clip.timeline_start = if collides {
                self.project()
                    .tracks
                    .iter()
                    .find(|t| t.id == track_id)
                    .map(|track| free_slot_on_track(track, desired, clip.duration))
                    .unwrap_or(desired)
            } else {
                desired
            };
            clip.transition_out = None;
            self.execute(Command::AddClip { track_id, clip }, cx);
            pasted += 1;
        }
        self.status = format!("pasted {} clip(s)", pasted).into();
        cx.notify();
    }

    fn split_at_playhead(&mut self, cx: &mut Context<Self>) {
        let time = self.playhead;
        let mut target = None;
        if let Some(selected) = &self.selected_clip
            && let Some((_, clip)) = self.project().find_clip(selected)
                && time > clip.timeline_start + 0.001
                    && time < clip.timeline_start + clip.duration - 0.001
                {
                    target = Some(selected.clone());
                }
        if target.is_none() {
            for track in &self.project().tracks {
                for clip in &track.clips {
                    if time > clip.timeline_start + 0.001
                        && time < clip.timeline_start + clip.duration - 0.001
                    {
                        target = Some(clip.id.clone());
                        break;
                    }
                }
                if target.is_some() {
                    break;
                }
            }
        }
        // multi-select: split every selected clip under the playhead as one undo step
        let multi: Vec<String> = self
            .multi_selection
            .iter()
            .filter(|id| {
                self.project().find_clip(id).is_some_and(|(_, clip)| {
                    time > clip.timeline_start + 0.001
                        && time < clip.timeline_start + clip.duration - 0.001
                })
            })
            .cloned()
            .collect();
        if multi.len() > 1 {
            let commands: Vec<Command> = multi
                .into_iter()
                .map(|clip_id| Command::SplitClip {
                    clip_id,
                    at: time,
                    left_id: format!("clip-{}", uuid_like()),
                    right_id: format!("clip-{}", uuid_like()),
                })
                .collect();
            self.execute(Command::Batch { commands }, cx);
            return;
        }
        let Some(clip_id) = target else {
            self.status = "nothing to split at playhead".into();
            cx.notify();
            return;
        };
        self.execute(
            Command::SplitClip {
                clip_id,
                at: time,
                left_id: format!("clip-{}", uuid_like()),
                right_id: format!("clip-{}", uuid_like()),
            },
            cx,
        );
    }

    fn open_project_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open project".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.first() {
                    let path = path.clone();
                    this.update(cx, |this, cx| {
                        match load_project_recovering(&path) {
                            Ok((project, recovered)) => {
                                this.engine = CommandEngine::new(project);
                                this.project_path = Some(path.clone());
                                this.selected_clip = None;
                                this.export_in = None;
                                this.export_out = None;
                                this.playhead = 0.0;
                                this.preview_at = -1.0;
                                this.preview_cache.clear();
                        this.render_generation += 1;
                                this.preview_cache_order.clear();
                                this.waveforms.clear();
                                this.filmstrips.clear();
                                this.dirty_since = None;
                                this.status = if recovered {
                                    format!("recovered autosave of {}", path.display()).into()
                                } else {
                                    format!("opened {}", path.display()).into()
                                };
                                this.render_preview_frame(cx);
                            }
                            Err(error) => {
                                this.status = format!("open failed: {error}").into();
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                }
        })
        .detach();
    }

    fn save_project(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.project_path.clone() {
            self.save_project_to(path, cx);
            return;
        }
        // A new project has no path yet. Ctrl+S should behave like Save As
        // instead of becoming a dead end after the first edit.
        let directory = std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir());
        let prompt = cx.prompt_for_new_path(&directory, Some("untitled.project.json"));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut path))) = prompt.await {
                if path.extension().is_none() {
                    path.set_extension("project.json");
                }
                this.update(cx, |this, cx| {
                    this.project_path = Some(path.clone());
                    this.save_project_to(path, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn save_project_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match self.project().save_json(&path) {
            Ok(()) => {
                self.status = format!("saved {}", path.display()).into();
                // the project file is authoritative now — drop the dirty flag
                // and the autosave so reopening never recovers stale state
                self.dirty_since = None;
                let backup = path.with_extension("autosave.json");
                if backup.exists() {
                    let _ = std::fs::remove_file(&backup);
                }
            }
            Err(error) => self.status = format!("save failed: {error}").into(),
        }
        cx.notify();
    }

    fn cancel_export(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.export_cancel {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            self.status = "cancelling export…".into();
        } else {
            self.status = "no export running".into();
        }
        cx.notify();
    }

    /// Headless export to the temp location — used by the control channel
    /// and tests where no save dialog can appear.
    fn export_project_headless(&mut self, cx: &mut Context<Self>) {
        if self.export_progress.is_some() {
            self.status = "export already running".into();
            cx.notify();
            return;
        }
        let output = std::env::temp_dir().join(format!("rustcut-studio-export.{}", self.export_format));
        self.export_project_to(output, cx);
    }

    fn export_project(&mut self, cx: &mut Context<Self>) {
        if self.export_progress.is_some() {
            self.status = "export already running".into();
            cx.notify();
            return;
        }
        // export where the user actually wants the file — the temp path is
        // only the fallback for headless/control-channel use
        let suggested = format!("rustcut-export.{}", self.export_format);
        let directory = self
            .project_path
            .as_ref()
            .and_then(|path| path.parent().map(|parent| parent.to_path_buf()))
            .unwrap_or_else(std::env::temp_dir);
        let prompt = cx.prompt_for_new_path(&directory, Some(&suggested));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut path))) = prompt.await {
                this.update(cx, |this, cx| {
                    let matches_format = path
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .is_some_and(|extension| extension.eq_ignore_ascii_case(&this.export_format));
                    if !matches_format {
                        // The dialog's format selector is authoritative;
                        // otherwise a typed or stale suffix silently changes
                        // the container underneath the selected preset.
                        path.set_extension(&this.export_format);
                    }
                    this.export_project_to(path, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn export_project_to(&mut self, output: PathBuf, cx: &mut Context<Self>) {
        if self.project().tracks.iter().all(|t| t.clips.is_empty()) {
            // ffmpeg on an empty graph fails minutes later with a cryptic
            // filter error — refuse early with an actionable message
            self.status = "nothing to export — add clips to the timeline first".into();
            cx.notify();
            return;
        }
        self.status = format!("exporting to {}", output.display()).into();
        cx.notify();
        // v1: synchronous export of the current project; progress UI lands
        // with the export panel milestone.
        let project = self.project().clone();
        let out = output.clone();
        // png "export" is a frame snapshot at the playhead — CapCut's
        // export-still workflow, full canvas resolution
        if self.export_format == "png" {
            let time = self.playhead;
            let config = ExportConfig::default();
            match rustcut::render::ffmpeg::render_preview_ppm(&project, time, &config) {
                Ok(ppm) => {
                    // render_preview_ppm returns a raw P6 ppm; re-encode as png
                    let parsed = image::load_from_memory_with_format(
                        &ppm,
                        image::ImageFormat::Pnm,
                    );
                    match parsed {
                        Ok(img) => {
                            let mut png = std::io::Cursor::new(Vec::new());
                            if img
                                .write_to(&mut png, image::ImageFormat::Png)
                                .is_ok()
                                && std::fs::write(&out, png.into_inner()).is_ok()
                            {
                                self.status = format!(
                                    "frame at {:.2}s exported to {}",
                                    time,
                                    out.display()
                                )
                                .into();
                            } else {
                                self.status = "frame export failed: write error".into();
                            }
                        }
                        Err(_) => {
                            self.status = "frame export failed: decode error".into();
                        }
                    }
                }
                Err(error) => {
                    self.status = format!("frame export failed: {error}").into();
                }
            }
            cx.notify();
            return;
        }
        let quality = self.export_quality;
        let size = self.export_size;
        let stream_copy = self.export_stream_copy;
        let platform = self.export_platform;
        let export_in = self.export_in;
        let export_out = self.export_out;
        let progress = Arc::new(rustcut::render::ffmpeg::ExportProgress::default());
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.export_progress = Some(progress.clone());
        self.export_cancel = Some(cancelled.clone());
        cx.spawn(async move |this, cx| {
            let result = smol::unblock(move || {
                let mut config = ExportConfig::default();
                config.export_start = export_in;
                config.export_end = export_out;
                config.stream_copy = stream_copy;
                config.crf = [28u8, 23, 18][quality];
                config.preset = ["ultrafast", "veryfast", "slow"][quality].to_string();
                config.audio_bitrate = ["96k", "160k", "256k"][quality].to_string();
                // platform presets tune the encode for the destination's
                // recompression pipeline: upload targets get generous bits
                // (they recompress anyway), archive gets slow high-quality
                match platform {
                    // youtube: 1080p floor, high quality — their VP9 recompress
                    // rewards clean input
                    1 => {
                        config.crf = 18;
                        config.preset = "slow".into();
                        let (cw, ch) = (project.canvas.width.max(1), project.canvas.height.max(1));
                        if ch < 1080 {
                            let target_w = (cw as f64 * 1080.0 / ch as f64).round() as u32 / 2 * 2;
                            config.output_size = Some((target_w, 1080));
                        }
                    }
                    // tiktok/reels/shorts: vertical 1080x1920 is the native
                    // ingestion format; horizontal canvases keep their aspect
                    // scaled to 1080 wide — the platform letterboxes
                    2 => {
                        config.crf = 20;
                        config.preset = "slow".into();
                        let (cw, ch) = (project.canvas.width.max(1), project.canvas.height.max(1));
                        if ch >= cw {
                            config.output_size = Some((1080, 1920));
                        } else {
                            config.output_size = Some((1080, (ch as f64 * 1080.0 / cw as f64).round() as u32 / 2 * 2));
                        }
                    }
                    // x/twitter: aggressive recompression — medium quality
                    // uploads survive it better than oversized ones
                    3 => {
                        config.crf = 24;
                        config.preset = "veryfast".into();
                        config.output_size = Some((1280, 720));
                    }
                    // archive: best x264 quality short of lossless
                    4 => {
                        config.crf = 14;
                        config.preset = "slow".into();
                    }
                    _ => {}
                }
                if size > 0 {
                    let target_h = [0u32, 1080, 720, 480][size];
                    let (cw, ch) = (project.canvas.width.max(1), project.canvas.height.max(1));
                    let target_w = (cw as f64 * target_h as f64 / ch as f64).round() as u32 / 2 * 2;
                    config.output_size = Some((target_w, target_h));
                }
                // render next to the target under a temp name and move over it
                // only once finished — anything watching the output path either
                // sees the old file or the complete new one, never a truncated
                // half-muxed mp4
                let temp_out = out.with_extension(format!(
                    "partial{}",
                    out.extension()
                        .and_then(|ext| ext.to_str())
                        .map(|ext| format!(".{ext}"))
                        .unwrap_or_default()
                ));
                let result = rustcut::render::ffmpeg::export_project_with_config_cancelled(
                    &project,
                    &temp_out,
                    &config,
                    cancelled,
                    progress,
                );
                result.and_then(|report| {
                    std::fs::rename(&temp_out, &out)
                        .map(|_| report)
                        .map_err(|error| {
                            let _ = std::fs::remove_file(&temp_out);
                            error.into()
                        })
                })
            })
            .await;
            this.update(cx, |this, cx| {
                this.export_progress = None;
                this.export_cancel = None;
                this.status = match result {
                    Ok(report) => if report.stream_copied {
                        format!("exported {:.2}s — passthrough, no re-encode", report.duration_seconds)
                    } else if stream_copy {
                        // user asked for passthrough but the project did not qualify —
                        // say so instead of silently billing the slow path
                        format!("exported {:.2}s — re-encoded (passthrough needs one untouched clip)", report.duration_seconds)
                    } else {
                        format!("exported {:.2}s", report.duration_seconds)
                    }
                    .into(),
                    Err(rustcut::render::ffmpeg::ExportError::Cancelled) => "export cancelled".into(),
                    Err(error) => format!("export failed: {error}").into(),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn media_bin_width(&self) -> f32 {
        // responsive: the bin yields width to keep the inspector visible
        // when the window narrows; below 820px it collapses to a rail
        if self.window_width < 820.0 {
            80.0
        } else if self.window_width < 1100.0 {
            170.0
        } else {
            MEDIA_BIN_WIDTH
        }
    }

    fn track_header_width(&self) -> f32 {
        // narrow windows cannot afford a full-width track header: shrink the
        // controls rail before sacrificing the clip viewport itself
        if self.window_width < 1100.0 {
            170.0
        } else {
            TRACK_HEADER_WIDTH
        }
    }

    fn center_content_height(&self) -> f32 {
        let chrome = 52.0 + 24.0 + 8.0; // title+status+borders
        (self.window_height - chrome).max(300.0)
    }

    fn timeline_height(&self) -> f32 {
        let track_count = self.project().tracks.len().max(1) as f32;
        let transport = 38.0;
        let ruler = 26.0;
        let center_h = self.center_content_height();
        ((transport + ruler + track_count * 44.0 + 8.0).min(center_h * 0.55))
            .max(160.0)
    }

    fn preview_fit_size(&self) -> (f32, f32) {
        // Share the root layout budget: the center column is what remains after
        // both sidebars, and the preview is what remains above the fixed timeline.
        // above the fixed timeline. Measuring prepaint bounds lags one frame
        // behind a resize, which made narrow windows keep a stale cover crop.
        let center_w = (self.window_width - self.media_bin_width() - self.inspector_width() - 2.0)
            .max(160.0);
        let preview_h = (self.center_content_height() - self.timeline_height() - 2.0).max(160.0);
        ((center_w - 28.0).max(1.0), (preview_h - 28.0).max(1.0))
    }

    fn zoom_timeline_to_fit(&mut self) {
        // fit the whole project into the visible timeline, like shift+z in
        // most editors — viewport math mirrors the scroll clamping
        let duration = self.duration();
        if duration <= 0.0 {
            return;
        }
        let viewport = (self.window_width
            - self.media_bin_width()
            - self.inspector_width()
            - self.track_header_width()
            - 60.0)
            .max(160.0);
        self.px_per_second = ((viewport - 40.0) / duration as f32).clamp(10.0, 640.0);
        self.timeline_scroll = 0.0;
    }

    fn inspector_width(&self) -> f32 {
        // responsive: the inspector yields width below 1100px so the
        // preview/timeline center column keeps a usable minimum; both
        // side panels shrink before the center does
        if self.window_width < 820.0 {
            185.0
        } else if self.window_width < 1100.0 {
            250.0
        } else {
            280.0
        }
    }

    fn compact_media_bin(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let mut column = v_flex()
            .id("media-bin")
            .w(px(self.media_bin_width()))
            .h_full()
            .overflow_y_scroll()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .p_2()
            .gap_2()
            .items_center()
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                for path in paths.paths() {
                    if path.is_file() {
                        this.import_to_pool(&path.to_path_buf(), cx);
                    }
                }
                cx.notify();
            }))
            .child(
                div()
                    .w(px(34.0))
                    .h(px(34.0))
                    .rounded(px(11.0))
                    .bg(theme.accent.opacity(0.18))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(KitIconName::Library),
            )
            .child(
                Button::new("import-media")
                    .icon(KitIconName::Import)
                    .tooltip("import media")
                    .primary()
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.import_media(window, cx);
                    })),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_1()
                    .child(
                        Button::new("record-screen")
                            .icon(IconName::Mic)
                            .tooltip(if self.screen_recording.is_some() { "stop screen recording" } else { "record screen" })
                            .xsmall()
                            .when(self.screen_recording.is_some(), |button| button.danger())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_screen_recording(cx);
                            })),
                    )
                    .child(
                        Button::new("import-captions")
                            .icon(IconName::FileText)
                            .tooltip("import captions")
                            .xsmall()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.import_captions(window, cx);
                            })),
                    )
                    .child(
                        Button::new("export-captions")
                            .icon(IconName::ExternalLink)
                            .tooltip("export captions")
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.export_captions(cx);
                            })),
                    ),
            );

        let mut seen = std::collections::HashSet::new();
        let pool_assets: Vec<(String, rustcut::model::AssetType)> = self
            .project()
            .media_pool
            .iter()
            .map(|asset| (asset.path.clone(), asset.media_type))
            .chain(
                self.project().tracks.iter().flat_map(|track| {
                    track
                        .clips
                        .iter()
                        .map(|clip| (clip.asset.path.clone(), clip.asset.media_type))
                }),
            )
            .collect();
        if pool_assets.iter().any(|(path, _)| !path.is_empty()) {
            column = column.child(
                div()
                    .w(px(42.0))
                    .h(px(1.0))
                    .bg(theme.border),
            );
        }
        for (path, media_type) in pool_assets {
            if path.is_empty() || !seen.insert(path.clone()) {
                continue;
            }
            let name = PathBuf::from(&path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            let poster = if matches!(media_type, rustcut::model::AssetType::Video | rustcut::model::AssetType::Image) {
                self.filmstrips
                    .get(&path)
                    .cloned()
                    .flatten()
                    .and_then(|(_, frames)| frames.first().cloned())
            } else {
                None
            };
            let icon = if media_type == rustcut::model::AssetType::Audio {
                KitIconName::Music
            } else {
                KitIconName::Image
            };
            column = column.child(
                div()
                    .id(format!("compact-media-{}", name))
                    .w(px(54.0))
                    .h(px(42.0))
                    .rounded(px(10.0))
                    .bg(theme.secondary.opacity(0.82))
                    .border_1()
                    .border_color(theme.border.opacity(0.55))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(theme.ring)
                    .when_some(poster.clone(), |el, source| {
                        el.child(
                            img(source)
                                .w(px(54.0))
                                .h(px(42.0))
                                .object_fit(gpui::ObjectFit::Cover),
                        )
                    })
                    .when(poster.is_none(), |el| el.child(icon))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.add_media_at_playhead(&path, media_type, cx);
                        }),
                    ),
            );
        }

        for (dir_env, dir_fallback, ext, media_type, track_kind, icon) in [
            (
                "RUSTCUT_SOUNDS_DIR",
                "assets/sounds",
                "wav",
                rustcut::model::AssetType::Audio,
                rustcut::model::TrackKind::Audio,
                KitIconName::Music,
            ),
            (
                "RUSTCUT_STICKERS_DIR",
                "assets/stickers",
                "png",
                rustcut::model::AssetType::Image,
                rustcut::model::TrackKind::Sticker,
                KitIconName::Star,
            ),
        ] {
            let lib_dir = std::env::var(dir_env)
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from(dir_fallback));
            if let Ok(entries) = std::fs::read_dir(&lib_dir) {
                let mut items: Vec<PathBuf> = entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| {
                        path.extension()
                            .map(|e| e == ext || (ext == "wav" && e == "mp3"))
                            .unwrap_or(false)
                    })
                    .collect();
                items.sort();
                if !items.is_empty() {
                    column = column.child(
                        div()
                            .w(px(42.0))
                            .h(px(1.0))
                            .bg(theme.border),
                    );
                }
                for item in items {
                    let name = item
                        .file_stem()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "item".into());
                    let path = item.to_string_lossy().into_owned();
                    column = column.child(
                        Button::new(format!("compact-lib-{}-{}", ext, name))
                            .icon(icon)
                            .tooltip(name)
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.add_media_at_playhead_to(
                                    &path,
                                    media_type,
                                    Some(track_kind),
                                    cx,
                                );
                            })),
                    );
                }
            }
        }
        column.into_any_element()
    }

    fn media_bin(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let compact = self.window_width < 820.0;
        let narrow_bin = self.media_bin_width() < 210.0;
        if compact {
            return self.compact_media_bin(cx).into_any_element();
        }
        let mut column = v_flex()
            .id("media-bin")
            .w(px(self.media_bin_width()))
            .h_full()
            .overflow_y_scroll()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .p_3()
            .gap_2()
            // native file-drop import: dragging media from the OS file manager
            // onto the bin imports straight into the pool, like every NLE
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                let mut imported = 0usize;
                for path in paths.paths() {
                    if path.is_file() {
                        this.import_to_pool(&path.to_path_buf(), cx);
                        imported += 1;
                    }
                }
                if imported > 0 {
                    this.status = format!("imported {} file(s)", imported).into();
                }
                cx.notify();
            }))
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(9.0))
                            .bg(theme.accent.opacity(0.18))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(KitIconName::Library),
                    )
                    .child(
                        v_flex()
                            .gap(px(0.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Library"),
                            )
                            .when(!compact, |col| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("click an asset to insert it"),
                                )
                            }),
                    ),
            );
        column = column.child(
            Button::new("import-media")
                .label(if compact { "Add" } else { "Import media…" })
                .tooltip("import video, audio, images or lottie files")
                .icon(KitIconName::Import)
                .primary()
                .small()
                .w_full()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.import_media(window, cx);
                })),
        );
        column = column.child(
            h_flex()
                .w_full()
                .gap_1()
                .child(
                    Button::new("record-screen")
                        .when(!narrow_bin, |button| {
                            button.label(if self.screen_recording.is_some() {
                                "Stop rec"
                            } else {
                                "Record"
                            })
                        })
                        .tooltip("record the screen into the media pool")
                        .icon(IconName::Mic)
                        .xsmall()
                        .flex_1()
                        .when(self.screen_recording.is_some(), |button| button.danger())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_screen_recording(cx);
                        })),
                )
                .child(
                    Button::new("import-captions")
                        .when(!narrow_bin, |button| button.label("Captions"))
                        .tooltip("import srt, vtt or ass subtitle files")
                        .icon(IconName::FileText)
                        .xsmall()
                        .flex_1()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.import_captions(window, cx);
                        })),
                )
                .child(
                    Button::new("export-captions")
                        .when(!narrow_bin, |button| button.label("Export"))
                        .tooltip("write timeline text as srt, vtt or ass subtitles")
                        .icon(IconName::ExternalLink)
                        .xsmall()
                        .flex_1()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.export_captions(cx);
                        })),
                ),
        );

        let mut seen = std::collections::HashSet::new();
        let pool_assets: Vec<(String, rustcut::model::AssetType)> = self
            .project()
            .media_pool
            .iter()
            .map(|asset| (asset.path.clone(), asset.media_type))
            .chain(
                self.project().tracks.iter().flat_map(|track| {
                    track
                        .clips
                        .iter()
                        .map(|clip| (clip.asset.path.clone(), clip.asset.media_type))
                }),
            )
            .collect();
        let asset_count = pool_assets
            .iter()
            .filter(|(path, _)| !path.is_empty())
            .count();
        if asset_count == 0 {
            column = column.child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .p_3()
                    .rounded(px(14.0))
                    .bg(theme.secondary.opacity(0.72))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Start with your footage"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Import clips or drop files here. Video, audio, images, captions and Lottie animations stay local in the project."),
                    ),
            );
        } else {
            column = column.child(
                div()
                    .pt_2()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child("MEDIA"),
            );
        }
        for (path, media_type) in pool_assets {
            if path.is_empty() || !seen.insert(path.clone()) {
                continue;
            }
            let name = PathBuf::from(&path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            let path = path.clone();
            let poster = if matches!(media_type, rustcut::model::AssetType::Video | rustcut::model::AssetType::Image) {
                self.filmstrips
                    .get(&path)
                    .cloned()
                    .flatten()
                    .and_then(|(_, frames)| frames.first().cloned())
            } else {
                None
            };
            let duration = self.pool_durations.get(&path).copied();
            let type_label = match media_type {
                rustcut::model::AssetType::Video => "video",
                rustcut::model::AssetType::Audio => "audio",
                rustcut::model::AssetType::Image => "image",
                rustcut::model::AssetType::Text => "text",
                rustcut::model::AssetType::Generated => "generated",
                rustcut::model::AssetType::Compound => "compound",
                rustcut::model::AssetType::Lottie => "lottie",
            };
            let meta = match duration {
                Some(secs) => {
                    let total = secs.round() as u64;
                    if total >= 60 {
                        format!("{} · {}:{:02}", type_label, total / 60, total % 60)
                    } else {
                        format!("{} · 0:{:02}", type_label, total)
                    }
                }
                None => type_label.to_string(),
            };
            column = column.child(
                div()
                    .id(format!("media-{}", name))
                    .flex_none()
                    .w_full()
                    .p_2()
                    .rounded(px(12.0))
                    .bg(theme.secondary.opacity(0.82))
                    .border_1()
                    .border_color(theme.border.opacity(0.55))
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .when_some(poster.clone(), |row, source| {
                                row.child(
                                    div()
                                        .w(px(68.0))
                                        .h(px(40.0))
                                        .flex_none()
                                        .rounded(px(8.0))
                                        .overflow_hidden()
                                        .bg(theme.background)
                                        .child(
                                            img(source)
                                                .w(px(68.0))
                                                .h(px(40.0))
                                                .rounded(px(8.0))
                                                .object_fit(gpui::ObjectFit::Cover),
                                        ),
                                )
                            })
                            .when(poster.is_none(), |row| {
                                row.child(
                                    div()
                                        .w(px(40.0))
                                        .h(px(40.0))
                                        .flex_none()
                                        .rounded(px(10.0))
                                        .bg(theme.accent.opacity(0.15))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(theme.ring)
                                        .child(if media_type == rustcut::model::AssetType::Audio {
                                            KitIconName::Music
                                        } else {
                                            KitIconName::Image
                                        }),
                                )
                            })
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground)
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .overflow_hidden()
                                            .child(name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(meta),
                                    ),
                            ),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.add_media_at_playhead(&path, media_type, cx);
                        }),
                    ),
            );
        }

        for (dir_env, dir_fallback, header, ext, media_type, track_kind, icon) in [
            (
                "RUSTCUT_SOUNDS_DIR",
                "assets/sounds",
                "SOUNDS",
                "wav",
                rustcut::model::AssetType::Audio,
                rustcut::model::TrackKind::Audio,
                KitIconName::Music,
            ),
            (
                "RUSTCUT_STICKERS_DIR",
                "assets/stickers",
                "STICKERS",
                "png",
                rustcut::model::AssetType::Image,
                rustcut::model::TrackKind::Sticker,
                KitIconName::Star,
            ),
        ] {
            let lib_dir = std::env::var(dir_env)
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from(dir_fallback));
            if let Ok(entries) = std::fs::read_dir(&lib_dir) {
                let mut items: Vec<PathBuf> = entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| {
                        path.extension()
                            .map(|e| e == ext || (ext == "wav" && e == "mp3"))
                            .unwrap_or(false)
                    })
                    .collect();
                items.sort();
                if !items.is_empty() {
                    column = column.child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.muted_foreground)
                            .pt_3()
                            .child(header),
                    );
                    let narrow_rows = self.media_bin_width() < 210.0;
                    let cell_width = if narrow_rows {
                        // At the intermediate sidebar width two columns leave
                        // only three or four characters after the icon. One
                        // full-width row keeps the built-in assets legible;
                        // the narrower rail is a separate compact control.
                        self.media_bin_width() - 28.0
                    } else {
                        ((self.media_bin_width() - 36.0) / 2.0).max(44.0)
                    };
                    let mut grid = h_flex().w_full().flex_wrap().gap_1();
                    for item in items {
                        let name = item
                            .file_stem()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "item".into());
                        let path = item.to_string_lossy().into_owned();
                        grid = grid.child(
                            div()
                                .id(format!("lib-{}-{}", ext, name))
                                .flex_none()
                                .w(px(cell_width))
                                .px_2()
                                .py(px(6.0))
                                .rounded(px(10.0))
                                .bg(theme.secondary.opacity(0.62))
                                .text_xs()
                                .text_color(theme.secondary_foreground)
                                .overflow_hidden()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(icon)
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .whitespace_nowrap()
                                                .text_ellipsis()
                                                .overflow_hidden()
                                                .child(name.clone()),
                                        ),
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.add_media_at_playhead_to(
                                            &path,
                                            media_type,
                                            Some(track_kind),
                                            cx,
                                        );
                                    }),
                                ),
                        );
                    }
                    column = column.child(grid);
                }
            }
        }
        column.into_any_element()
    }

    fn preview_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let duration = self.duration();
        let frame_rate = self.project().frame_rate;
        // Fit the frame into the panel: the center pane is what remains after
        // the fixed sidebars, and the preview shares its column with the
        // timeline — a 16:9-ish fit keeps every project aspect visible.
        let canvas_w = self.project().canvas.width.max(1) as f32;
        let canvas_h = self.project().canvas.height.max(1) as f32;
        let (fit_w, fit_h) = self.preview_fit_size();
        let scale = (fit_w / canvas_w).min(fit_h / canvas_h).max(0.05);
        let img_w = (canvas_w * scale).max(1.0);
        let img_h = (canvas_h * scale).max(1.0);
        let preview_entity = cx.entity();
        v_flex()
            .h_full()
            .w_full()
            .bg(theme.background)
            .on_prepaint(move |bounds, _window, cx| {
                preview_entity.update(cx, |state, _| {
                    state.preview_bounds = Some(bounds);
                })
            })
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .p_3()
                    // first-run guidance: with no media the preview is a
                    // black void — tell the user what to do instead
                    .when(self.preview.is_none(), |el| {
                        let empty = self.project().tracks.iter().all(|t| t.clips.is_empty());
                        el.child(
                            v_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(theme.muted_foreground)
                                        .child(if empty {
                                            "import media or press +text to start cutting"
                                        } else {
                                            "no frame — scrub the playhead"
                                        }),
                                )
                                .when(empty, |col| {
                                    col.child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground.opacity(0.6))
                                            .child("drop files anywhere on the window"),
                                    )
                                }),
                        )
                    })
                    .when_some(self.preview.clone(), |el, image| {
                        let img_entity = cx.entity();
                        let canvas_w2 = canvas_w;
                        let img_w2 = img_w;
                        el.child(
                            div()
                                .id("preview-canvas")
                                .w(px(img_w))
                                .h(px(img_h))
                                .on_prepaint(move |bounds, _window, cx| {
                                    img_entity.update(cx, |state, _| {
                                        state.preview_img_bounds = Some(bounds);
                                    })
                                })
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                        if let Some(sel) = this.selected_clip.clone()
                                            && this
                                                .project()
                                                .find_clip(&sel)
                                                .map(|(_, c)| c.asset.media_type != rustcut::model::AssetType::Audio)
                                                .unwrap_or(false)
                                            {
                                                this.preview_dragging = true;
                                                this.drag_origin = Some((event.position, sel));
                                                cx.notify();
                                            }
                                    }),
                                )
                                .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                                    if !this.preview_dragging {
                                        return;
                                    }
                                    let Some((origin, clip_id)) = this.drag_origin.clone() else {
                                        return;
                                    };
                                    let scale = if canvas_w2 > 0.0 {
                                        img_w2 / canvas_w2
                                    } else {
                                        1.0
                                    };
                                    let dx = f32::from(event.position.x - origin.x) / scale.max(0.01);
                                    let dy = f32::from(event.position.y - origin.y) / scale.max(0.01);
                                    if let Some((_, clip)) = this.project().find_clip(&clip_id) {
                                        let mut transform = clip.transform.clone();
                                        let base = this.drag_base_transform.unwrap_or((transform.x, transform.y));
                                        if this.drag_base_transform.is_none() {
                                            this.drag_base_transform = Some((transform.x, transform.y));
                                        }
                                        transform.x = base.0 + dx as f64;
                                        transform.y = base.1 + dy as f64;
                                        this.execute(
                                            Command::SetTransform {
                                                clip_id: clip_id.clone(),
                                                transform,
                                            },
                                            cx,
                                        );
                                    }
                                }))
                                .on_mouse_up(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        if this.preview_dragging {
                                            this.preview_dragging = false;
                                            this.drag_origin = None;
                                            this.drag_base_transform = None;
                                            cx.notify();
                                        }
                                    }),
                                )
                                .child(
                                    img(image)
                                        .rounded(px(10.0))
                                        .object_fit(ObjectFit::Contain)
                                        .w(px(img_w))
                                        .h(px(img_h)),
                                )
                                .when(self.compare_view, |el| {
                                    // corner labels make the split read
                                    // without remembering which side is which
                                    let chip = |text: &str, left: bool| {
                                        let chip_div = div()
                                            .absolute()
                                            .top(px(6.0))
                                            .px_1()
                                            .rounded(px(5.0))
                                            .bg(hsla(0.0, 0.0, 0.0, 0.6))
                                            .text_xs()
                                            .text_color(theme.foreground.opacity(0.88))
                                            .child(text.to_string());
                                        if left {
                                            chip_div.left(px(6.0))
                                        } else {
                                            chip_div.left(px(img_w / 2.0 + 6.0))
                                        }
                                    };
                                    el.child(chip("original", true))
                                        .child(chip("graded", false))
                                })
                                .when(self.guide_mode > 0, |el| {
                                    // OpenCut-style composition guides over the
                                    // preview: thirds grid, center crosshair,
                                    // and vertical-platform safe zones so text
                                    // is not placed under TikTok/Shorts UI chrome
                                    let line = theme.ring.opacity(0.48);
                                    let zone = theme.ring.opacity(0.08);
                                    let zone_edge = theme.ring.opacity(0.38);
                                    let mut overlay = div()
                                        .absolute()
                                        .top(px(0.0))
                                        .left(px(0.0))
                                        .w(px(img_w))
                                        .h(px(img_h));
                                    let vline = |x: f32, h: f32, color: gpui::Hsla| {
                                        div()
                                            .absolute()
                                            .left(px(x))
                                            .top(px(0.0))
                                            .w(px(1.0))
                                            .h(px(h))
                                            .bg(color)
                                    };
                                    let hline = |y: f32, w: f32, color: gpui::Hsla| {
                                        div()
                                            .absolute()
                                            .left(px(0.0))
                                            .top(px(y))
                                            .w(px(w))
                                            .h(px(1.0))
                                            .bg(color)
                                    };
                                    // rule-of-thirds in every mode
                                    overlay = overlay
                                        .child(vline(img_w / 3.0, img_h, line))
                                        .child(vline(img_w * 2.0 / 3.0, img_h, line))
                                        .child(hline(img_h / 3.0, img_w, line))
                                        .child(hline(img_h * 2.0 / 3.0, img_w, line));
                                    if self.guide_mode >= 2 {
                                        // center crosshair
                                        overlay = overlay
                                            .child(vline(img_w / 2.0, img_h, line))
                                            .child(hline(img_h / 2.0, img_w, line));
                                    }
                                    if self.guide_mode == 3 {
                                        // vertical-platform safe zones: right
                                        // action rail ~15% and bottom caption/
                                        // description area ~22% (TikTok/Reels/
                                        // Shorts all sit in these regions)
                                        let rail_w = img_w * 0.15;
                                        let bottom_h = img_h * 0.22;
                                        overlay = overlay
                                            .child(
                                                div()
                                                    .absolute()
                                                    .left(px(img_w - rail_w))
                                                    .top(px(0.0))
                                                    .w(px(rail_w))
                                                    .h(px(img_h))
                                                    .bg(zone)
                                                    .border_l_1()
                                                    .border_color(zone_edge),
                                            )
                                            .child(
                                                div()
                                                    .absolute()
                                                    .left(px(0.0))
                                                    .top(px(img_h - bottom_h))
                                                    .w(px(img_w))
                                                    .h(px(bottom_h))
                                                    .bg(zone)
                                                    .border_t_1()
                                                    .border_color(zone_edge),
                                            );
                                    }
                                    el.child(overlay)
                                }),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_h(px(48.0))
                    .px_3()
                    .items_center()
                    .gap_2()
                    .bg(theme.title_bar)
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .w(px(156.0))
                            .px_2()
                            .py_1()
                            .rounded(px(9.0))
                            .bg(theme.secondary)
                            .text_xs()
                            .text_color(theme.secondary_foreground)
                            .child(format!(
                                "{} / {}",
                                format_timecode(self.playhead, frame_rate),
                                format_timecode(duration, frame_rate),
                            )),
                    )
                    .child(div().flex_1())
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("transport-back")
                                    .icon(KitIconName::SkipBack)
                                    .ghost()
                                    .tooltip("go to start (home)")
                                    .small()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.scrub_to(0.0, cx);
                                    })),
                            )
                            .child(
                                Button::new("transport-play")
                                    .icon(if self.playing {
                                        IconName::Pause
                                    } else {
                                        IconName::Play
                                    })
                                    .tooltip("play / pause (space)")
                                    .primary()
                                    .rounded(ButtonRounded::Large)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_playback(cx);
                                    })),
                            )
                            .child(
                                Button::new("transport-end")
                                    .icon(KitIconName::SkipForward)
                                    .ghost()
                                    .tooltip("go to end (end)")
                                    .small()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.scrub_to(duration, cx);
                                    })),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("compare-toggle")
                                    .label(if self.compare_view { "A/B on" } else { "A/B" })
                                    .tooltip("compare original vs graded (ctrl-b)")
                                    .ghost()
                                    .xsmall()
                                    .when(self.compare_view, |button| button.primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_compare(cx);
                                    })),
                            )
                            .child(
                                Button::new("guide-toggle")
                                    .label(match self.guide_mode {
                                        1 => "thirds",
                                        2 => "center",
                                        3 => "safe",
                                        _ => "guides",
                                    })
                                    .tooltip("cycle composition guides")
                                    .ghost()
                                    .xsmall()
                                    .when(self.guide_mode > 0, |button| button.primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.guide_mode = (this.guide_mode + 1) % 4;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("loop-toggle")
                                    .label("loop")
                                    .tooltip("loop playback within in/out points (ctrl-l)")
                                    .ghost()
                                    .xsmall()
                                    .when(self.loop_playback, |button| button.primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.loop_playback = !this.loop_playback;
                                        cx.notify();
                                    })),
                            )
                            .child({
                                let rate_label = format!("{}x", self.playback_rate);
                                Button::new("playback-rate")
                                    .label(rate_label)
                                    .ghost()
                                    .tooltip("playback speed")
                                    .xsmall()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.playback_rate = match this.playback_rate {
                                            r if r < 0.75 => 1.0,
                                            r if r < 1.25 => 1.5,
                                            r if r < 1.75 => 2.0,
                                            _ => 0.5,
                                        };
                                        if this.playing {
                                            this.playback_anchor =
                                                Some((std::time::Instant::now(), this.playhead));
                                            if let Some(playback) = &this.audio_playback {
                                                playback.set_speed(this.playback_rate as f32);
                                            }
                                        }
                                        cx.notify();
                                    }))
                            }),
                    ),
            )
    }

    fn inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let inspector_subtitle = self
            .selected_clip
            .as_deref()
            .and_then(|id| self.project().find_clip(id))
            .map(|(_, clip)| {
                if clip.name.is_empty() {
                    "selected clip".to_string()
                } else {
                    clip.name.clone()
                }
            })
            .unwrap_or_else(|| "nothing selected".into());
        let mut column = v_flex()
            .id("inspector")
            .w(px(self.inspector_width()))
            .h_full()
            .overflow_y_scroll()
            .bg(theme.sidebar)
            .border_l_1()
            .border_color(theme.border)
            .p_3()
            .gap_3()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some((h_clip, h_track, h_point, h_idx)) = this.dragging_kf_handle.clone() {
                    let bounds_key = format!("{}:{}", h_clip, h_track);
                    if let Some(bounds) = cx
                        .try_global::<StudioBoundsStore>()
                        .and_then(|store| store.0.get(&bounds_key).copied())
                    {
                        let x: f32 = (event.position.x - bounds.origin.x).into();
                        let y: f32 = (event.position.y - bounds.origin.y).into();
                        let frac = (x / 220.0).clamp(0.0, 1.0) as f64;
                        let yfrac = (y / 48.0).clamp(0.0, 1.0) as f64;
                        if let Some((_, clip)) = this
                            .project()
                            .find_clip(&h_clip)
                            .map(|(t, c)| (t.clone(), c.clone()))
                        {
                            let mut keyframes = clip.keyframes.clone();
                            if let Some(track) = keyframes.get_mut(h_track) {
                                let tmax = track
                                    .points
                                    .last()
                                    .map(|p| p.time)
                                    .unwrap_or(clip.duration)
                                    .max(clip.duration)
                                    .max(0.001);
                                let (mut vmin, mut vmax) = (f64::INFINITY, f64::NEG_INFINITY);
                                for p in &track.points {
                                    vmin = vmin.min(p.value);
                                    vmax = vmax.max(p.value);
                                }
                                if (vmax - vmin).abs() < 1e-9 {
                                    vmin -= 0.5;
                                    vmax += 0.5;
                                }
                                let pad = (vmax - vmin) * 0.12;
                                vmin -= pad;
                                vmax += pad;
                                let time = frac * tmax;
                                let value = vmin + (1.0 - yfrac) * (vmax - vmin);
                                if h_point > 0 && h_point < track.points.len() {
                                    let (left_time, left_value, right_time, right_value) = {
                                        let l = &track.points[h_point - 1];
                                        let r = &track.points[h_point];
                                        (l.time, l.value, r.time, r.value)
                                    };
                                    let span_t = (right_time - left_time).max(1e-9);
                                    let span_v = right_value - left_value;
                                    if span_v.abs() > 1e-9 {
                                        let cx_rel = ((time - left_time) / span_t).clamp(0.0, 1.0);
                                        let cy_rel = ((value - left_value) / span_v).clamp(-1.0, 2.0);
                                        let point = &mut track.points[h_point];
                                        let mut controls = point.bezier.unwrap_or([0.42, 0.0, 0.58, 1.0]);
                                        if h_idx == 0 {
                                            controls[0] = cx_rel;
                                            controls[1] = cy_rel;
                                        } else {
                                            controls[2] = cx_rel;
                                            controls[3] = cy_rel;
                                        }
                                        point.bezier = Some(controls);
                                        this.execute(
                                            Command::SetKeyframes {
                                                clip_id: h_clip.clone(),
                                                keyframes,
                                            },
                                            cx,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    return;
                }
                let Some((clip_id, track_index, point_index, drag_tmax, drag_vmin, drag_vmax)) =
                    this.dragging_kf.clone()
                else {
                    return;
                };
                let bounds_key = format!("{}:{}", clip_id, track_index);
                let Some(bounds) = cx
                    .try_global::<StudioBoundsStore>()
                    .and_then(|store| store.0.get(&bounds_key).copied())
                else {
                    return;
                };
                let x: f32 = (event.position.x - bounds.origin.x).into();
                let y: f32 = (event.position.y - bounds.origin.y).into();
                let frac = (x / 220.0).clamp(0.0, 1.0) as f64;
                let yfrac = (y / 48.0).clamp(0.0, 1.0) as f64;
                let Some((_, clip)) = this
                    .project()
                    .find_clip(&clip_id)
                    .map(|(t, c)| (t.clone(), c.clone()))
                else {
                    this.dragging_kf = None;
                    return;
                };
                let mut keyframes = clip.keyframes.clone();
                let Some(track) = keyframes.get_mut(track_index) else {
                    this.dragging_kf = None;
                    return;
                };
                if track.points.is_empty() || point_index >= track.points.len() {
                    this.dragging_kf = None;
                    return;
                }
                let tmax = drag_tmax;
                let vmin = drag_vmin;
                let vmax = drag_vmax;
                let new_time = (frac * tmax).clamp(0.0, clip.duration.max(tmax));
                let new_value = vmin + (1.0 - yfrac) * (vmax - vmin);
                if let Some(point) = track.points.get_mut(point_index) {
                    point.time = new_time;
                    point.value = new_value;
                }
                // dragging left/right past neighbours reorders — keep the
                // track sorted and follow the point to its new index
                track.points.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
                if let Some(new_index) = track
                    .points
                    .iter()
                    .position(|p| (p.time - new_time).abs() < 1e-9 && (p.value - new_value).abs() < 1e-9)
                {
                    this.dragging_kf = Some((
                        clip_id.clone(),
                        track_index,
                        new_index,
                        drag_tmax,
                        drag_vmin,
                        drag_vmax,
                    ));
                }
                this.execute(
                    Command::SetKeyframes {
                        clip_id: clip_id.clone(),
                        keyframes,
                    },
                    cx,
                );
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging_kf.is_some() || this.dragging_kf_handle.is_some() {
                        this.dragging_kf = None;
                        this.dragging_kf_handle = None;
                        cx.notify();
                    }
                }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(30.0))
                            .h(px(30.0))
                            .rounded(px(10.0))
                            .bg(theme.accent.opacity(0.18))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(IconName::Inspector),
                    )
                    .child(
                        v_flex()
                            .gap(px(0.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Inspector"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .child(inspector_subtitle),
                            ),
                    ),
            );
        let inspector_heading = |title: &'static str| {
            div()
                .pt_2()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(title)
        };
        if self.multi_selection.len() > 1 {
            // multi-clip operations: nest into a compound, or treat the
            // selection as multicam angles — group them or align their
            // audio automatically
            column = column.child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("multi-compound")
                            .label("compound")
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.compound_selected_clips(cx);
                            })),
                    )
                    .child(
                        Button::new("multi-mcgroup")
                            .label("multicam")
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.multicam_group_selected(cx);
                            })),
                    )
                    .child(
                        Button::new("multi-grid")
                            .label("grid")
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.arrange_selected_grid(cx);
                            })),
                    )
                    .child(
                        Button::new("multi-mcsync")
                            .label("sync audio")
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.multicam_sync_selected(cx);
                            })),
                    )
                    .child(
                        Button::new("multi-group")
                            .label("group")
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let ids = this.multi_selection.clone();
                                if ids.len() >= 2 {
                                    this.execute(
                                        Command::SetClipGroup {
                                            clip_ids: ids,
                                            group_id: Some(format!("group-{}", uuid_like())),
                                        },
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        Button::new("multi-ungroup")
                            .label("ungroup")
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let ids = this.multi_selection.clone();
                                if !ids.is_empty() {
                                    this.execute(
                                        Command::SetClipGroup {
                                            clip_ids: ids,
                                            group_id: None,
                                        },
                                        cx,
                                    );
                                }
                            })),
                    ),
            );
        }
        if let Some(clip_id) = &self.selected_clip {
            if let Some((_, clip)) = self.project().find_clip(clip_id) {
                // type gating: audio clips have no pixels, so video-only
                // controls (opacity, fit/flip, tracking, visual transitions)
                // are hidden instead of silently doing nothing
                let is_audio_clip = clip.asset.media_type == rustcut::model::AssetType::Audio;
                // speech/silence tools need an audio stream — images, text
                // and generated clips have none
                let has_sound = matches!(
                    clip.asset.media_type,
                    rustcut::model::AssetType::Video
                        | rustcut::model::AssetType::Audio
                        | rustcut::model::AssetType::Compound
                );
                // offline media relink is the single most important action
                // for a missing clip — it goes at the very top, before
                // everything else, or nobody ever finds it
                if self.offline_media.contains(&clip.asset.path) {
                    let clip_id_rl = clip_id.clone();
                    column = column.child(
                        v_flex()
                            .gap_1()
                            .child(
                                Button::new("clip-relink")
                                    .label("relink missing media…")
                                    .xsmall()
                                    .primary()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.relink_offline_clip(&clip_id_rl, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("source file not found on disk"),
                            ),
                    );
                }
                let clip_name = clip.name.clone();
                let clip_info = format!(
                    "start {:.2}s · duration {:.2}s · speed {:.2}x",
                    clip.timeline_start, clip.duration, clip.speed
                );
                let effects_count = clip.effects.len();
                // the clip name doubles as the rename editor — type and the
                // clip is renamed on every change
                let _ = clip_name;
                column = column.child(inspector_heading("CLIP"));
                column = column.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("clip name"),
                );
                column = column.child(Input::new(&self.rename_input).small().w_full());
                if clip.text_content.is_some() {
                    column = column.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("text content"),
                    );
                    column = column.child(Input::new(&self.text_input).small().w_full());
                    if let Some(style) = &clip.text_style {
                        let clip_id_ts = clip_id.clone();
                        let clip_id_ts2 = clip_id.clone();
                        let clip_id_ts3 = clip_id.clone();
                        let font_size = style.font_size;
                        column = column.child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(format!("font size {:.0}", font_size)),
                                )
                                .child(
                                    Button::new("font-down")
                                        .icon(IconName::Minus)
                                        .xsmall()
                                        .ghost()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.step_font_size(&clip_id_ts, -4.0, cx);
                                        })),
                                )
                                .child(
                                    Button::new("font-up")
                                        .icon(IconName::Plus)
                                        .xsmall()
                                        .ghost()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.step_font_size(&clip_id_ts2, 4.0, cx);
                                        })),
                                ),
                        );
                        let colors = ["white", "black", "red", "yellow", "#66ccff", "#ff88cc"];
                        let mut color_row = h_flex().gap_1().items_center().child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("color"),
                        );
                        for color in colors {
                            let clip_id_c = clip_id_ts3.clone();
                            let color_string = color.to_string();
                            let swatch = ui_color(color);
                            let active = clip.text_style.as_ref().map(|style| style.color == color).unwrap_or(false);
                            color_row = color_row.child(
                                div()
                                    .w(px(16.0))
                                    .h(px(16.0))
                                    .rounded_full()
                                    .bg(swatch)
                                    .border_2()
                                    .border_color(if active { theme.ring } else { theme.border })
                                    .cursor_pointer()
                                    .hover(|el| el.border_color(theme.ring))
                                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        if let Some((_, clip)) = this
                                            .project()
                                            .find_clip(&clip_id_c)
                                            .map(|(t, c)| (t, c.clone()))
                                            && let Some(mut style) = clip.text_style.clone() {
                                                style.color = color_string.clone();
                                                this.execute(
                                                    Command::SetTextStyle {
                                                        clip_id: clip_id_c.clone(),
                                                        style,
                                                    },
                                                    cx,
                                                );
                                            }
                                    })),
                            );
                        }
                        column = column.child(color_row);
                        // CapCut-style text templates: fully styled presets
                        // in one click instead of tuning six sliders
                        let styles: Vec<(&str, rustcut::model::TextStyle)> = vec![
                            ("title", rustcut::model::TextStyle {
                                font_size: 96.0,
                                color: "white".into(),
                                border_color: "black".into(),
                                border_width: 4.0,
                                shadow_y: 4.0,
                                ..Default::default()
                            }),
                            ("subtitle", rustcut::model::TextStyle {
                                font_size: 42.0,
                                color: "white".into(),
                                border_width: 0.0,
                                background_color: "black@0.55".into(),
                                box_padding: 10.0,
                                shadow_y: 0.0,
                                shadow_color: "black@0".into(),
                                ..Default::default()
                            }),
                            ("neon", rustcut::model::TextStyle {
                                font_size: 72.0,
                                color: "#66ffcc".into(),
                                border_color: "#00ff99@0.8".into(),
                                border_width: 1.5,
                                shadow_x: 0.0,
                                shadow_y: 0.0,
                                shadow_color: "#00ff99@0.9".into(),
                                ..Default::default()
                            }),
                            ("impact", rustcut::model::TextStyle {
                                font_size: 110.0,
                                color: "yellow".into(),
                                border_color: "black".into(),
                                border_width: 8.0,
                                shadow_x: 4.0,
                                shadow_y: 6.0,
                                shadow_color: "black@0.8".into(),
                                ..Default::default()
                            }),
                        ];
                        let mut style_row = h_flex().gap_1().items_center().child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("style"),
                        );
                        for (label, style) in styles {
                            let clip_id_sty = clip_id_ts3.clone();
                            let style = style.clone();
                            style_row = style_row.child(
                                Button::new(format!("tstyle-{}", label))
                                    .label(label)
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.execute(
                                            Command::SetTextStyle {
                                                clip_id: clip_id_sty.clone(),
                                                style: style.clone(),
                                            },
                                            cx,
                                        );
                                    })),
                            );
                        }
                        column = column.child(style_row);
                    }
                }
                column = column.child(inspector_heading("APPEARANCE & MIX"));
                if !is_audio_clip {
                    column = column.child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("opacity"),
                            )
                            .child(Slider::new(&self.opacity_slider)),
                    );
                }
                if has_sound {
                    column = column.child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("volume"),
                            )
                            .child(Slider::new(&self.volume_slider)),
                    );
                }
                column = column.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(clip_info),
                );
                column = column.child(inspector_heading("TIMING"));
                let clip_id_speed = clip_id.clone();
                let mut speed_row = h_flex().flex_wrap().gap_1().items_center().child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("speed"),
                );
                for preset in [0.5_f64, 1.0, 2.0, 4.0] {
                    let clip_id_sp = clip_id_speed.clone();
                    speed_row = speed_row.child(
                        Button::new(format!("speed-{}", preset))
                            .label(format!("{}x", preset))
                            .xsmall()
                            .when((clip.speed - preset).abs() < 0.001, |b| b.primary())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.execute(
                                    Command::SetSpeed {
                                        clip_id: clip_id_sp.clone(),
                                        speed: preset,
                                    },
                                    cx,
                                );
                            })),
                    );
                }
                // fine adjustment beyond the presets, CapCut-style 0.1x steps
                for (label, delta) in [("-", -0.1_f64), ("+", 0.1_f64)] {
                    let clip_id_fine = clip_id_speed.clone();
                    speed_row = speed_row.child(
                        Button::new(format!("speed-fine-{}", label))
                            .label(label)
                            .xsmall()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some((_, clip)) = this
                                    .project()
                                    .find_clip(&clip_id_fine)
                                    .map(|(t, c)| (t, c.clone()))
                                {
                                    let speed = (clip.speed + delta).clamp(0.25, 4.0);
                                    this.execute(
                                        Command::SetSpeed {
                                            clip_id: clip_id_fine.clone(),
                                            speed,
                                        },
                                        cx,
                                    );
                                }
                            })),
                    );
                }
                column = column.child(speed_row);
                column = column.child(inspector_heading("CLIP STATE"));
                let clip_id_er = clip_id.clone();
                let clip_id_er2 = clip_id.clone();
                let enabled = clip.enabled;
                let reversed = clip.reverse;
                column = column.child(
                    h_flex()
                        .flex_wrap()
                        .gap_1()
                        .items_center()
                        .child(
                            Button::new("clip-enabled")
                                .label(if enabled { "enabled" } else { "disabled" })
                                .xsmall()
                                .when(!enabled, |b| b.primary())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some((_, clip)) =
                                        this.project().find_clip(&clip_id_er).map(|(t, c)| (t, c.clone()))
                                    {
                                        this.execute(
                                            Command::SetClipEnabled {
                                                clip_id: clip_id_er.clone(),
                                                enabled: !clip.enabled,
                                            },
                                            cx,
                                        );
                                    }
                                })),
                        )
                        .child(
                            Button::new("clip-reverse")
                                .label(if reversed { "reversed" } else { "reverse" })
                                .xsmall()
                                .when(reversed, |b| b.primary())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some((_, clip)) =
                                        this.project().find_clip(&clip_id_er2).map(|(t, c)| (t, c.clone()))
                                    {
                                        this.execute(
                                            Command::SetReverse {
                                                clip_id: clip_id_er2.clone(),
                                                reverse: !clip.reverse,
                                            },
                                            cx,
                                        );
                                    }
                                })),
                        )
                        .when(!is_audio_clip, |row| {
                            row.child({
                            let frozen = clip.freeze_frame.is_some();
                            let clip_id_fz = clip_id.clone();
                            Button::new("clip-freeze")
                                .label(if frozen { "frozen" } else { "freeze" })
                                .xsmall()
                                .when(frozen, |b| b.primary())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some((_, clip)) =
                                        this.project().find_clip(&clip_id_fz).map(|(t, c)| (t, c.clone()))
                                    {
                                        let local = (this.playhead - clip.timeline_start)
                                            .clamp(0.0, clip.duration);
                                        let freeze = if clip.freeze_frame.is_some() {
                                            None
                                        } else {
                                            Some(local)
                                        };
                                        this.execute(
                                            Command::SetFreezeFrame {
                                                clip_id: clip_id_fz.clone(),
                                                freeze_frame: freeze,
                                            },
                                            cx,
                                        );
                                    }
                                }))
                            })
                        })
                        .when(has_sound, |row| {
                            row.child({
                            let pitched = !clip.maintain_pitch;
                            let clip_id_mp = clip_id.clone();
                            Button::new("clip-pitch")
                                .label(if pitched { "tape pitch" } else { "keep pitch" })
                                .xsmall()
                                .when(pitched, |b| b.primary())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some((_, clip)) =
                                        this.project().find_clip(&clip_id_mp).map(|(t, c)| (t, c.clone()))
                                    {
                                        this.execute(
                                            Command::SetMaintainPitch {
                                                clip_id: clip_id_mp.clone(),
                                                maintain_pitch: !clip.maintain_pitch,
                                            },
                                            cx,
                                        );
                                    }
                                }))
                            })
                        })

                )
                .when(!is_audio_clip, |el| {
                    el.child(
                    h_flex()
                        .flex_wrap()
                        .gap_1()
                        .items_center()
                        .child({
                            let fit = clip.fit_mode;
                            let clip_id_fit = clip_id.clone();
                            Button::new("clip-fit")
                                .label(match fit {
                                    rustcut::model::FitMode::Fit => "fit",
                                    rustcut::model::FitMode::Fill => "fill",
                                    rustcut::model::FitMode::Stretch => "stretch",
                                    rustcut::model::FitMode::BlurFill => "blur fill",
                                })
                                .xsmall()
                                .when(fit != rustcut::model::FitMode::Fit, |b| b.primary())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some((_, clip)) =
                                        this.project().find_clip(&clip_id_fit).map(|(t, c)| (t, c.clone()))
                                    {
                                        let next = match clip.fit_mode {
                                            rustcut::model::FitMode::Fit => rustcut::model::FitMode::Fill,
                                            rustcut::model::FitMode::Fill => rustcut::model::FitMode::BlurFill,
                                            rustcut::model::FitMode::BlurFill => rustcut::model::FitMode::Stretch,
                                            rustcut::model::FitMode::Stretch => rustcut::model::FitMode::Fit,
                                        };
                                        this.execute(
                                            Command::SetFitMode {
                                                clip_id: clip_id_fit.clone(),
                                                fit_mode: next,
                                            },
                                            cx,
                                        );
                                    }
                                }))
                        })
                        .child({
                            let flow = clip.optical_flow;
                            let clip_id_of = clip_id.clone();
                            Button::new("clip-optical-flow")
                                .label(if flow { "flow ✓" } else { "flow" })
                                .xsmall()
                                .when(flow, |b| b.primary())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some((_, clip)) =
                                        this.project().find_clip(&clip_id_of).map(|(t, c)| (t, c.clone()))
                                    {
                                        this.execute(
                                            Command::SetOpticalFlow {
                                                clip_id: clip_id_of.clone(),
                                                optical_flow: !clip.optical_flow,
                                            },
                                            cx,
                                        );
                                    }
                                }))
                        })
                        .child({
                            let flipped = clip.transform.flip_horizontal;
                            let clip_id_fh = clip_id.clone();
                            Button::new("clip-flip-h")
                                .label(if flipped { "flip ✓" } else { "flip" })
                                .xsmall()
                                .when(flipped, |b| b.primary())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some((_, clip)) =
                                        this.project().find_clip(&clip_id_fh).map(|(t, c)| (t, c.clone()))
                                    {
                                        let mut transform = clip.transform.clone();
                                        transform.flip_horizontal = !transform.flip_horizontal;
                                        this.execute(
                                            Command::SetTransform {
                                                clip_id: clip_id_fh.clone(),
                                                transform,
                                            },
                                            cx,
                                        );
                                    }
                                }))
                        })

                    )
                })
                .child({
                    let swatches = ["#56c977", "#3fa75e", "#2e8248", "#25653a", "#4b5a50", "#303a34"];
                    let mut swatch_row = h_flex().gap_1().items_center().child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("label"),
                    );
                    for hex in swatches {
                        let clip_id_sw = clip_id.clone();
                        let hex_string = hex.to_string();
                        let active = clip.color.as_deref() == Some(hex);
                        swatch_row = swatch_row.child(
                            div()
                                .w(px(16.0))
                                .h(px(16.0))
                                .rounded_full()
                                .bg(ui_color(hex))
                                .border_2()
                                .border_color(if active { theme.ring } else { theme.border })
                                .cursor_pointer()
                                .hover(|el| el.border_color(theme.ring))
                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some((_, clip)) = this
                                        .project()
                                        .find_clip(&clip_id_sw)
                                        .map(|(t, c)| (t, c.clone()))
                                    {
                                        let next = if clip.color.as_deref() == Some(hex_string.as_str()) {
                                            None
                                        } else {
                                            Some(hex_string.clone())
                                        };
                                        this.execute(
                                            Command::SetClipColor {
                                                clip_id: clip_id_sw.clone(),
                                                color: next,
                                            },
                                            cx,
                                        );
                                    }
                                })),
                        );
                    }
                    swatch_row
                })
                .child(
                    div()
                        .text_xs()
                        .pt_2()
                        .text_color(theme.muted_foreground)
                        .child("AI TOOLS"),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_1()
                        .items_center()
                        .when(has_sound, |row| {
                            row.child({
                                let clip_id_tr = clip_id.clone();
                                Button::new("clip-transcribe")
                                    .label("transcribe")
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.transcribe_clip(&clip_id_tr, cx);
                                    }))
                            })
                        })
                        .when(has_sound, |row| {
                            row.child({
                                let clip_id_tw = clip_id.clone();
                                Button::new("clip-transcribe-words")
                                    .label("words")
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.transcribe_clip_mode(&clip_id_tw, true, cx);
                                    }))
                            })
                        })
                        .child({
                            let is_text = clip.asset.media_type == rustcut::model::AssetType::Text;
                            let clip_id_tts = clip_id.clone();
                            Button::new("clip-tts")
                                .label("tts")
                                .xsmall()
                                .when(!is_text, |b| b.ghost())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.tts_clip(&clip_id_tts, cx);
                                }))
                        })
                        .when(has_sound, |row| {
                            row.child({
                                Button::new("cut-silence")
                                    .label("cut silence")
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.cut_silence_selected(cx);
                                    }))
                            })
                        })
                        .when(has_sound, |row| {
                            row.child({
                                Button::new("cut-fillers")
                                    .label("cut fillers")
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.cut_fillers_selected(cx);
                                    }))
                            })
                        })
                        .when(!is_audio_clip, |row| {
                            row.child({
                                Button::new("auto-reframe")
                                    .label("auto reframe")
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.auto_reframe_selected(cx);
                                    }))
                            })
                        })
                        .when(!is_audio_clip, |row| {
                            row.child({
                                Button::new("remove-background")
                                    .label("remove bg")
                                    .tooltip("detect a solid background and apply editable chroma key")
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_background_selected(cx);
                                    }))
                            })
                        })

                );
                // motion tracking: template-follow the primary video and
                // either stabilize this clip (when it is the primary) or
                // attach an overlay to the background motion
                {
                    let _clip_id_mt = clip_id.clone();
                    // video-only analysis tools — hidden for audio clips
                    if !is_audio_clip {
                    column = column.child(
                        h_flex()
                            .flex_wrap()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new("motion-track-face")
                                    .label("track face")
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.start_motion_tracking_mode(true, cx);
                                    })),
                            )
                            .child(
                                Button::new("motion-track")
                                    .label("track motion")
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.start_motion_tracking(cx);
                                    })),
                            )
                            .child(
                                Button::new("motion-track-planar")
                                    .label("track planar")
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.start_planar_tracking(cx);
                                    })),
                            )
                            .child(
                                Button::new("face-blur")
                                    .label("blur faces")
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.start_face_blur(cx);
                                    })),
                            )


                            .when(has_sound, |row| {
                                row.child(
                                    Button::new("detach-audio")
                                        .label("detach audio")
                                        .xsmall()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.detach_selected_audio(cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("scene-split")
                                    .label("scene split")
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.auto_split_at_scenes(cx);
                                    })),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("track motion — stabilize or pin overlays"),
                            ),
                    );
                    }
                }
                column = column.child(inspector_heading("TRANSITIONS"));
                // transitions
                let clip_id_tr = clip_id.clone();
                let current_transition = clip.transition_out.clone();
                if let Some(tr) = &current_transition {
                    let clip_id_rm = clip_id_tr.clone();
                    column = column.child(
                        h_flex()
                            .flex_wrap()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(format!("transition: {} {:.1}s", tr.kind.name(), tr.duration)),
                            )
                            .child(
                                Button::new("tr-dur-minus")
                                    .icon(IconName::Minus)
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener({
                                        let clip_id_d = clip_id_rm.clone();
                                        let tr = tr.clone();
                                        move |this, _, _, cx| {
                                            let mut tr = tr.clone();
                                            tr.duration = (tr.duration - 0.2).max(0.2);
                                            this.execute(
                                                Command::SetTransitionOut {
                                                    clip_id: clip_id_d.clone(),
                                                    transition: Some(tr),
                                                },
                                                cx,
                                            );
                                        }
                                    })),
                            )
                            .child(
                                Button::new("tr-dur-plus")
                                    .icon(IconName::Plus)
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener({
                                        let clip_id_d = clip_id_rm.clone();
                                        let tr = tr.clone();
                                        move |this, _, _, cx| {
                                            let mut tr = tr.clone();
                                            tr.duration = (tr.duration + 0.2).min(5.0);
                                            this.execute(
                                                Command::SetTransitionOut {
                                                    clip_id: clip_id_d.clone(),
                                                    transition: Some(tr),
                                                },
                                                cx,
                                            );
                                        }
                                    })),
                            )
                            .child(
                                Button::new("rm-transition")
                                    .icon(KitIconName::X)
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.execute(
                                            Command::SetTransitionOut {
                                                clip_id: clip_id_rm.clone(),
                                                transition: None,
                                            },
                                            cx,
                                        );
                                    })),
                            ),
                    );
                }
                // visual transitions are meaningless on audio-only clips
                if !is_audio_clip {
                column = column.child(
                    Button::new("toggle-transition-picker")
                        .icon(if self.show_transition_picker { KitIconName::ChevronDown } else { KitIconName::ChevronRight })
                        .label(if self.show_transition_picker { "hide transition browser" } else { "add transition" })
                        .ghost()
                        .xsmall()
                        .w_full()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_transition_picker = !this.show_transition_picker;
                            cx.notify();
                        })),
                );
                if self.show_transition_picker {
                let mut tr_list = v_flex()
                    .gap_1()
                    .id("tr-add-list")
                    .max_h(px(140.0))
                    .overflow_y_scroll();
                for kind in rustcut::model::TransitionKind::all() {
                    let clip_id_add = clip_id_tr.clone();
                    tr_list = tr_list.child(
                        Button::new(format!("addtr-{}", kind.name()))
                            .label(kind.name())
                            .xsmall()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.execute(
                                    Command::SetTransitionOut {
                                        clip_id: clip_id_add.clone(),
                                        transition: Some(rustcut::model::Transition {
                                            id: format!("tr-{}", uuid_like()),
                                            kind,
                                            duration: 1.0,
                                            alignment: rustcut::model::TransitionAlignment::Center,
                                        }),
                                    },
                                    cx,
                                );
                            })),
                    );
                }
                column = column.child(tr_list);
                }
                }
                column = column.child(inspector_heading("ANIMATION"));
                // animation presets — one-click synthesized keyframe moves;
                // visual motion only, pointless on audio clips
                if !is_audio_clip {
                column = column.child(
                    div()
                        .text_xs()
                        .pt_2()
                        .text_color(theme.muted_foreground)
                        .child("animate"),
                );
                let mut anim_row = h_flex().gap_1().items_center().flex_wrap();
                for (preset_name, label) in [
                    ("ken_burns", "ken burns"),
                    ("fade_in", "fade in"),
                    ("fade_out", "fade out"),
                    ("zoom_in", "zoom in"),
                    ("zoom_fit", "zoom to fit"),
                    ("zoom_out", "zoom out"),
                    ("shake", "shake"),
                    ("spin", "spin"),
                    ("bounce_in", "bounce"),
                    ("typewriter", "typewriter"),
                    ("fade_up", "fade up"),
                    ("slide_in_left", "slide in"),
                    ("rotate_in", "rotate in"),
                ] {
                    let clip_id_anim = clip_id.clone();
                    anim_row = anim_row.child(
                        Button::new(format!("anim-{}", preset_name))
                            .label(label)
                            .xsmall()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(preset) =
                                    rustcut::commands::ClipAnimationPreset::from_name(preset_name)
                                {
                                    this.execute(
                                        Command::ApplyClipAnimation {
                                            clip_id: clip_id_anim.clone(),
                                            preset,
                                        },
                                        cx,
                                    );
                                }
                            })),
                    );
                }
                column = column.child(anim_row);
                }
                // keyframe editor: every existing track on the clip with its
                // points — jump to a point, cycle its easing, delete it.
                // without this the keyframe system was write-only
                if !clip.keyframes.is_empty() {
                    column = column.child(
                        div()
                            .text_xs()
                            .pt_2()
                            .text_color(theme.muted_foreground)
                            .child("keyframes"),
                    );
                    for (track_index, kf_track) in clip.keyframes.iter().enumerate() {
                        let mut header = h_flex().gap_1().items_center();
                        header = header.child(
                            div()
                                .text_xs()
                                .text_color(theme.secondary_foreground)
                                .child(format!("{} · {} pts", kf_track.property, kf_track.points.len())),
                        );
                        column = column.child(header);
                        // visual curve — easing-aware rasterization, click
                        // anywhere on it to scrub the playhead to that time
                        if let Some(bitmap) =
                            rasterize_keyframe_curve(
                                &kf_track.points,
                                clip.duration,
                                220,
                                48,
                                self.playhead - clip.timeline_start,
                            )
                            && let Some(image) = rgba_to_render_image(220, 48, &bitmap) {
                                let clip_id_curve = clip_id.clone();
                                let tmax = kf_track
                                    .points
                                    .last()
                                    .map(|p| p.time)
                                    .unwrap_or(clip.duration)
                                    .max(clip.duration)
                                    .max(0.001);
                                let bounds_key = format!("{}:{}", clip_id_curve, track_index);
                                let bounds_key_paint = bounds_key.clone();
                                column = column.child(
                                    div()
                                        .w(px(220.0))
                                        .h(px(48.0))
                                        .on_prepaint(move |bounds, _window, cx| {
                                            cx.update_global::<StudioBoundsStore, ()>(|store, _| {
                                                store.0.insert(bounds_key_paint.clone(), bounds);
                                            });
                                        })
                                        .child(
                                            img(image)
                                                .w(px(220.0))
                                                .h(px(48.0))
                                                .object_fit(gpui::ObjectFit::Fill),
                                        )
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                                let Some((frac, yfrac)) = cx
                                                    .try_global::<StudioBoundsStore>()
                                                    .and_then(|store| store.0.get(&bounds_key).copied())
                                                    .map(|bounds| {
                                                        let x: f32 =
                                                            (event.position.x - bounds.origin.x).into();
                                                        let y: f32 =
                                                            (event.position.y - bounds.origin.y).into();
                                                        ((x / 220.0).clamp(0.0, 1.0) as f64, (y / 48.0).clamp(0.0, 1.0) as f64)
                                                    })
                                                else {
                                                    return;
                                                };
                                                // shift+click inserts a point on the
                                                // envelope — value sampled from the
                                                // curve itself so the shape is
                                                // unchanged until the user drags it
                                                if event.modifiers.shift {
                                                    if let Some((_, clip)) = this
                                                        .project()
                                                        .find_clip(&clip_id_curve)
                                                        .map(|(t, c)| (t.clone(), c.clone()))
                                                    {
                                                        let mut keyframes = clip.keyframes.clone();
                                                        if let Some(track) = keyframes.get_mut(track_index) {
                                                            let t = (frac * tmax).clamp(0.0, tmax);
                                                            let v = rustcut::animation::sample_keyframes(
                                                                &track.points,
                                                                t,
                                                            )
                                                            .unwrap_or(click_fallback_value(track));
                                                            let easing = track
                                                                .points
                                                                .first()
                                                                .map(|p| p.easing)
                                                                .unwrap_or(rustcut::model::Easing::Linear);
                                                            track.points.push(rustcut::model::Keyframe {
                                                                time: t,
                                                                value: v,
                                                                easing,
                                                                bezier: None,
                                                            });
                                                            track.points.sort_by(|a, b| {
                                                                a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal)
                                                            });
                                                            this.execute(
                                                                Command::SetKeyframes {
                                                                    clip_id: clip_id_curve.clone(),
                                                                    keyframes,
                                                                },
                                                                cx,
                                                            );
                                                        }
                                                    }
                                                    return;
                                                }
                                                // hit-test: grab a point within
                                                // 8px before treating it as a scrub
                                                if let Some((_, clip)) = this
                                                    .project()
                                                    .find_clip(&clip_id_curve)
                                                    .map(|(t, c)| (t.clone(), c.clone()))
                                                {
                                                    // bezier control handles win the
                                                    // hit-test — they sit close to
                                                    // their owner points but mean a
                                                    // different edit
                                                    if let Some(track) = clip.keyframes.get(track_index) {
                                                        let (mut vmin, mut vmax) = (f64::INFINITY, f64::NEG_INFINITY);
                                                        for p in &track.points {
                                                            vmin = vmin.min(p.value);
                                                            vmax = vmax.max(p.value);
                                                        }
                                                        if (vmax - vmin).abs() < 1e-9 {
                                                            vmin -= 0.5;
                                                            vmax += 0.5;
                                                        }
                                                        let pad = (vmax - vmin) * 0.12;
                                                        vmin -= pad;
                                                        vmax += pad;
                                                        let mut grabbed = false;
                                                        for pi in 1..track.points.len() {
                                                            let right = &track.points[pi];
                                                            if right.easing != rustcut::model::Easing::Bezier {
                                                                continue;
                                                            }
                                                            let left = &track.points[pi - 1];
                                                            let span_t = (right.time - left.time).max(1e-9);
                                                            let span_v = right.value - left.value;
                                                            if span_v.abs() < 1e-9 {
                                                                continue;
                                                            }
                                                            let controls = right.bezier.unwrap_or([0.42, 0.0, 0.58, 1.0]);
                                                            for (h_idx, cx_rel, cy_rel) in [(0u8, controls[0], controls[1]), (1u8, controls[2], controls[3])] {
                                                                let ht = left.time + cx_rel.clamp(0.0, 1.0) * span_t;
                                                                let hv = left.value + cy_rel * span_v;
                                                                // clamp into the strip exactly like the
                                                                // rasterizer does — overshooting handles
                                                                // pin to the edge visually and must be
                                                                // grabbable there
                                                                let hx_px = (ht / tmax * 219.0).clamp(0.0, 219.0);
                                                                let hy_frac = 1.0 - (hv - vmin) / (vmax - vmin);
                                                                let hy_px = (hy_frac * 47.0).clamp(0.0, 47.0);
                                                                let click_x_px = frac * 220.0;
                                                                let click_y_px = yfrac * 48.0;
                                                                let dx = hx_px - click_x_px;
                                                                let dy = hy_px - click_y_px;
                                                                if (dx * dx + dy * dy).sqrt() < 9.0 {
                                                                    this.dragging_kf_handle = Some((
                                                                        clip_id_curve.clone(),
                                                                        track_index,
                                                                        pi,
                                                                        h_idx,
                                                                    ));
                                                                    grabbed = true;
                                                                    break;
                                                                }
                                                            }
                                                            if grabbed {
                                                                break;
                                                            }
                                                        }
                                                        if grabbed {
                                                            return;
                                                        }
                                                    }
                                                }
                                                if let Some((_, clip)) = this
                                                    .project()
                                                    .find_clip(&clip_id_curve)
                                                    .map(|(t, c)| (t.clone(), c.clone()))
                                                {
                                                    if let Some(track) = clip.keyframes.get(track_index)
                                                        && !track.points.is_empty()
                                                    {
                                                        let (mut vmin, mut vmax) = (f64::INFINITY, f64::NEG_INFINITY);
                                                        for p in &track.points {
                                                            vmin = vmin.min(p.value);
                                                            vmax = vmax.max(p.value);
                                                        }
                                                        if (vmax - vmin).abs() < 1e-9 {
                                                            vmin -= 0.5;
                                                            vmax += 0.5;
                                                        }
                                                        let pad = (vmax - vmin) * 0.12;
                                                        vmin -= pad;
                                                        vmax += pad;
                                                        let click_time = frac * tmax;
                                                        let click_val = vmin + (1.0 - yfrac) * (vmax - vmin);
                                                        let mut best: Option<(usize, f64)> = None;
                                                        for (pi, p) in track.points.iter().enumerate() {
                                                            let dx = (p.time - click_time) / tmax * 220.0;
                                                            let dy = (p.value - click_val) / (vmax - vmin) * 48.0;
                                                            let d = (dx * dx + dy * dy).sqrt();
                                                            if d < 8.0 && best.map(|(_, bd)| d < bd).unwrap_or(true) {
                                                                best = Some((pi, d));
                                                            }
                                                        }
                                                        if let Some((pi, _)) = best {
                                                            // freeze the mapping for
                                                            // the whole drag — recomputing
                                                            // it per move makes the point
                                                            // chase its own tail
                                                            this.dragging_kf = Some((
                                                                clip_id_curve.clone(),
                                                                track_index,
                                                                pi,
                                                                tmax,
                                                                vmin,
                                                                vmax,
                                                            ));
                                                            return;
                                                        }
                                                    }
                                                    this.scrub_to(
                                                        clip.timeline_start + frac * tmax,
                                                        cx,
                                                    );
                                                }
                                            }),
                                        ),
                                );
                            }
                        let mut points_row = h_flex().gap_1().items_center().flex_wrap();
                        for (point_index, point) in kf_track.points.iter().enumerate() {
                            let clip_id_kf = clip_id.clone();
                            let time = point.time;
                            // click jumps the playhead to the point — the
                            // property editors then show exactly its value
                            points_row = points_row.child(
                                Button::new(format!("kfjump-{}-{}-{}", clip_id_kf, track_index, point_index))
                                    .label(format!("{time:.2}s·{:.2}", point.value))
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some((_, clip)) = this.project().find_clip(&clip_id_kf).map(|(t, c)| (t.clone(), c.clone())) {
                                            this.scrub_to(clip.timeline_start + time, cx);
                                        }
                                    })),
                            );
                            let easing_label = match point.easing {
                                rustcut::model::Easing::Linear => "lin",
                                rustcut::model::Easing::EaseIn => "in",
                                rustcut::model::Easing::EaseOut => "out",
                                rustcut::model::Easing::EaseInOut => "io",
                                rustcut::model::Easing::Bezier => "bez",
                                rustcut::model::Easing::Hold => "hold",
                            };
                            let clip_id_ease = clip_id.clone();
                            let property_ease = kf_track.property.clone();
                            points_row = points_row.child(
                                Button::new(format!("kfease-{}-{}-{}", clip_id_ease, track_index, point_index))
                                    .label(easing_label)
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let Some((_, clip)) = this.project().find_clip(&clip_id_ease).map(|(t, c)| (t.clone(), c.clone())) else {
                                            return;
                                        };
                                        let mut keyframes = clip.keyframes.clone();
                                        let Some(track) = keyframes.iter_mut().find(|t| t.property == property_ease) else {
                                            return;
                                        };
                                        let Some(point) = track.points.get_mut(point_index) else {
                                            return;
                                        };
                                        point.easing = match point.easing {
                                            rustcut::model::Easing::Linear => rustcut::model::Easing::EaseIn,
                                            rustcut::model::Easing::EaseIn => rustcut::model::Easing::EaseOut,
                                            rustcut::model::Easing::EaseOut => rustcut::model::Easing::EaseInOut,
                                            rustcut::model::Easing::EaseInOut => rustcut::model::Easing::Bezier,
                                            rustcut::model::Easing::Bezier => rustcut::model::Easing::Hold,
                                            rustcut::model::Easing::Hold => rustcut::model::Easing::Linear,
                                        };
                                        this.execute(
                                            Command::SetKeyframes {
                                                clip_id: clip_id_ease.clone(),
                                                keyframes,
                                            },
                                            cx,
                                        );
                                    })),
                            );
                            let clip_id_del = clip_id.clone();
                            let property_del = kf_track.property.clone();
                            points_row = points_row.child(
                                Button::new(format!("kfdel-{}-{}-{}", clip_id_del, track_index, point_index))
                                    .label("x")
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let Some((_, clip)) = this.project().find_clip(&clip_id_del).map(|(t, c)| (t.clone(), c.clone())) else {
                                            return;
                                        };
                                        let mut keyframes = clip.keyframes.clone();
                                        let Some(position) = keyframes.iter().position(|t| t.property == property_del) else {
                                            return;
                                        };
                                        keyframes[position].points.remove(point_index);
                                        if keyframes[position].points.is_empty() {
                                            keyframes.remove(position);
                                        }
                                        this.execute(
                                            Command::SetKeyframes {
                                                clip_id: clip_id_del.clone(),
                                                keyframes,
                                            },
                                            cx,
                                        );
                                    })),
                            );
                        }
                        column = column.child(points_row);
                    }
                }
                // iMovie-style fade handles: one-click volume envelope —
                // volume automation needs an audio stream
                if has_sound {
                let mut fade_row = h_flex().gap_1().items_center();
                fade_row = fade_row.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("fades"),
                );
                for (label, fi, fo) in [
                    ("in 0.5", 0.5, 0.0),
                    ("out 0.5", 0.0, 0.5),
                    ("both", 0.5, 0.5),
                    ("clear", 0.0, 0.0),
                ] {
                    let clip_id_fade = clip_id.clone();
                    fade_row = fade_row.child(
                        Button::new(format!("fade-{}-{}", label, clip_id_fade))
                            .label(label)
                            .xsmall()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.execute(
                                    Command::ApplyAudioFades {
                                        clip_id: clip_id_fade.clone(),
                                        fade_in: fi,
                                        fade_out: fo,
                                    },
                                    cx,
                                );
                            })),
                    );
                }
                column = column.child(fade_row);
                }
                // keyframes: add/remove at playhead for animatable properties
                column = column.child(
                    div().pt_2().child(
                        Button::new("kf-section-toggle")
                            .icon(if self.kf_section_open { KitIconName::ChevronDown } else { KitIconName::ChevronRight })
                            .label("keyframes at playhead")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.kf_section_open = !this.kf_section_open;
                                cx.notify();
                            })),
                    ),
                );
                let clip_id_kf = clip_id.clone();
                // audio clips automate sound properties only — visual
                // keyframes would write values nothing ever reads
                let keyframe_props: &[&str] = if is_audio_clip {
                    &["volume", "pan", "speed"]
                } else {
                    &["opacity", "scale", "position_x", "position_y", "rotation", "volume", "pan", "speed"]
                };
                let mut kf_column = v_flex().gap_1();
                // collapsed by default — eight mostly-empty rows eat half the
                // inspector; the header click toggles this open
                for property in keyframe_props {
                    let clip_id_p = clip_id_kf.clone();
                    let existing = clip
                        .keyframes
                        .iter()
                        .find(|track| track.property == canonical_keyframe_property(property))
                        .map(|track| track.points.len())
                        .unwrap_or(0);
                    // collapsed: rows that already hold keys stay visible so
                    // active automation never hides behind the toggle — only
                    // empty rows fold away
                    if !self.kf_section_open && existing == 0 {
                        continue;
                    }
                    kf_column = kf_column.child(
                        h_flex()
                            .flex_wrap()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new(format!("kf-{}", property))
                                    .icon(KitIconName::Diamond)
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_keyframe_at_playhead(&clip_id_p, property, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("{} ({})", property, existing)),
                            ),
                    );
                }
                column = column.child(kf_column);
                // draggable keyframe graph per keyframed property
                let graph_width = 248.0_f32;
                let graph_height = 40.0_f32;
                for track in clip.keyframes.iter() {
                    if track.points.is_empty() {
                        continue;
                    }
                    let property = track.property.clone();
                    let clip_duration = clip.duration.max(0.01);
                    let (mut vmin, mut vmax) = (f64::INFINITY, f64::NEG_INFINITY);
                    for point in &track.points {
                        vmin = vmin.min(point.value);
                        vmax = vmax.max(point.value);
                    }
                    if (vmax - vmin).abs() < 0.001 {
                        vmax = vmin + 1.0;
                    }
                    let pad = (vmax - vmin) * 0.15;
                    vmin -= pad;
                    vmax += pad;
                    let graph_entity = cx.entity();
                    let prop_bounds = property.clone();
                    let mut graph = div()
                        .relative()
                        .w(px(graph_width))
                        .h(px(graph_height))
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.border)
                        .rounded(px(7.0))
                        .on_prepaint(move |bounds, _window, cx| {
                            graph_entity.update(cx, |state, _| {
                                state
                                    .kf_graph_bounds
                                    .insert(prop_bounds.clone(), bounds);
                            })
                        });
                    let _track_points = track.points.clone();
                    for (point_index, point) in track.points.iter().enumerate() {
                        let x = ((point.time / clip_duration) as f32 * graph_width)
                            .clamp(0.0, graph_width - 8.0);
                        let frac = ((point.value - vmin) / (vmax - vmin)) as f32;
                        let y = (1.0 - frac) * (graph_height - 8.0);
                        let prop_drag = property.clone();
                        let clip_id_drag = clip_id.clone();
                        graph = graph.child(
                            div()
                                .id(format!("kfpt-{}-{}", property, point_index))
                                .absolute()
                                .left(px(x))
                                .top(px(y))
                                .w(px(8.0))
                                .h(px(8.0))
                                .bg(theme.ring)
                                .rounded(px(5.0))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.kf_dragging =
                                            Some((prop_drag.clone(), point_index));
                                        let _ = &clip_id_drag;
                                        cx.notify();
                                    }),
                                ),
                        );
                    }
                    // drag surface: move/up handlers on the graph box
                    let prop_move = property.clone();
                    let clip_id_move = clip_id.clone();
                    let graph = graph
                        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                            let Some((prop, point_index)) = this.kf_dragging.clone() else {
                                return;
                            };
                            if prop != prop_move {
                                return;
                            }
                            // position within the graph: use the event position
                            // relative to the inspector content origin. The graph
                            // width/height are fixed constants.
                            let Some((_, clip)) = this
                                .project()
                                .find_clip(&clip_id_move)
                                .map(|(t, c)| (t, c.clone()))
                            else {
                                return;
                            };
                            let Some(bounds) = this.kf_graph_bounds.get(&prop_move).copied() else {
                                return;
                            };
                            let local_x: f32 = (event.position.x - bounds.origin.x).into();
                            let local_y: f32 = (event.position.y - bounds.origin.y).into();
                            let mut keyframes = clip.keyframes.clone();
                            let Some(track) = keyframes
                                .iter_mut()
                                .find(|t| t.property == prop_move)
                            else {
                                return;
                            };
                            if point_index >= track.points.len() {
                                return;
                            }
                            // recompute normalization from current points
                            let (mut vmin, mut vmax) = (f64::INFINITY, f64::NEG_INFINITY);
                            for p in &track.points {
                                vmin = vmin.min(p.value);
                                vmax = vmax.max(p.value);
                            }
                            if (vmax - vmin).abs() < 0.001 {
                                vmax = vmin + 1.0;
                            }
                            let pad = (vmax - vmin) * 0.15;
                            vmin -= pad;
                            vmax += pad;
                            let duration = clip.duration.max(0.01);
                            let frac_x = (local_x / graph_width).clamp(0.0, 1.0) as f64;
                            let frac_y = (1.0 - (local_y / graph_height)).clamp(0.0, 1.0) as f64;
                            let mut new_time = (frac_x * duration).clamp(0.0, duration);
                            if point_index > 0 {
                                new_time = new_time.max(track.points[point_index - 1].time + 0.01);
                            }
                            if point_index + 1 < track.points.len() {
                                new_time = new_time.min(track.points[point_index + 1].time - 0.01);
                            }
                            track.points[point_index].time = new_time;
                            track.points[point_index].value = vmin + frac_y * (vmax - vmin);
                            this.execute(
                                Command::SetKeyframes {
                                    clip_id: clip_id_move.clone(),
                                    keyframes,
                                },
                                cx,
                            );
                        }))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if this.kf_dragging.is_some() {
                                    this.kf_dragging = None;
                                    cx.notify();
                                }
                            }),
                        );
                    // easing of the keyframe nearest the playhead cycles with
                    // the small button — CapCut/OpenCut expose the same set
                    // (linear/ease-in/out/in-out/bezier/hold) per keyframe
                    let easing_now = {
                        let local = (self.playhead - clip.timeline_start)
                            .clamp(0.0, clip.duration);
                        track
                            .points
                            .iter()
                            .min_by(|a, b| {
                                (a.time - local)
                                    .abs()
                                    .partial_cmp(&(b.time - local).abs())
                                    .unwrap_or(std::cmp::Ordering::Equal)
                            })
                            .filter(|p| (p.time - local).abs() <= 0.5)
                            .map(|p| format!("{:?}", p.easing).to_lowercase())
                            .unwrap_or_else(|| "—".into())
                    };
                    let clip_id_ease = clip_id.clone();
                    let property_ease = property.clone();
                    column = column.child(
                        v_flex()
                            .gap_1()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(format!("{} curve", property)),
                                    )
                                    .child(
                                        Button::new(format!("ease-{}", property))
                                            .label(format!("ease: {}", easing_now))
                                            .xsmall()
                                            .ghost()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let Some((_, clip)) = this
                                                    .project()
                                                    .find_clip(&clip_id_ease)
                                                    .map(|(t, c)| (t, c.clone()))
                                                else {
                                                    return;
                                                };
                                                let local = (this.playhead - clip.timeline_start)
                                                    .clamp(0.0, clip.duration);
                                                let mut keyframes = clip.keyframes.clone();
                                                let prop = canonical_keyframe_property(&property_ease);
                                                // effect.* properties are stored verbatim
                                                let prop = if property_ease.starts_with("effect.") {
                                                    property_ease.as_str()
                                                } else {
                                                    prop
                                                };
                                                let Some(track) = keyframes
                                                    .iter_mut()
                                                    .find(|t| t.property == prop)
                                                else {
                                                    return;
                                                };
                                                let Some(index) = track
                                                    .points
                                                    .iter()
                                                    .enumerate()
                                                    .min_by(|(_, a), (_, b)| {
                                                        (a.time - local)
                                                            .abs()
                                                            .partial_cmp(&(b.time - local).abs())
                                                            .unwrap_or(std::cmp::Ordering::Equal)
                                                    })
                                                    .map(|(i, _)| i)
                                                    .filter(|&i| {
                                                        (track.points[i].time - local).abs() <= 0.5
                                                    })
                                                else {
                                                    this.status = "no keyframe near playhead".into();
                                                    cx.notify();
                                                    return;
                                                };
                                                use rustcut::model::Easing;
                                                track.points[index].easing =
                                                    match track.points[index].easing {
                                                        Easing::Linear => Easing::EaseIn,
                                                        Easing::EaseIn => Easing::EaseOut,
                                                        Easing::EaseOut => Easing::EaseInOut,
                                                        Easing::EaseInOut => Easing::Bezier,
                                                        Easing::Bezier => Easing::Hold,
                                                        Easing::Hold => Easing::Linear,
                                                    };
                                                let next =
                                                    format!("{:?}", track.points[index].easing);
                                                this.execute(
                                                    Command::SetKeyframes {
                                                        clip_id: clip_id_ease.clone(),
                                                        keyframes,
                                                    },
                                                    cx,
                                                );
                                                this.status =
                                                    format!("easing: {}", next.to_lowercase()).into();
                                            })),
                                    ),
                            )
                            .child(graph),
                    );
                }
                column = column.child(inspector_heading("TRANSFORM"));
                // transform steppers: position / scale / rotation
                // spatial transform / blend / crop are pixel operations —
                // hidden for audio-only clips
                if !is_audio_clip {
                column = column.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("transform"),
                );
                let clip_id_tf = clip_id.clone();
                let transform_rows: [(&str, f64, f64); 4] = [
                    ("x", clip.transform.x, 10.0),
                    ("y", clip.transform.y, 10.0),
                    ("scale", clip.transform.scale_x, 0.1),
                    ("rotation", clip.transform.rotation_degrees, 5.0),
                ];
                let mut tf_column = v_flex().gap_1();
                for (label, value, step) in transform_rows {
                    let clip_id_a = clip_id_tf.clone();
                    let clip_id_b = clip_id_tf.clone();
                    tf_column = tf_column.child(
                        h_flex()
                            .flex_wrap()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .w(px(52.0))
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(label),
                            )
                            .child(
                                Button::new(format!("tf-{}-down", label))
                                    .icon(IconName::Minus)
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.step_transform(&clip_id_a, label, -step, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .w(px(56.0))
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(format!("{value:.1}")),
                            )
                            .child(
                                Button::new(format!("tf-{}-up", label))
                                    .icon(IconName::Plus)
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.step_transform(&clip_id_b, label, step, cx);
                                    })),
                            ),
                    );
                }
                column = column.child(tf_column);
                // blend mode cycler
                let clip_id_bl = clip_id.clone();
                let current_blend = format!("{:?}", clip.blend_mode);
                column = column.child(
                    h_flex()
                        .flex_wrap()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("blend"),
                        )
                        .child(
                            Button::new("blend-cycle")
                                .label(current_blend.to_lowercase())
                                .xsmall()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some((_, clip)) =
                                        this.project().find_clip(&clip_id_bl).map(|(t, c)| (t, c.clone()))
                                    {
                                        let modes = rustcut::model::BlendMode::all();
                                        let index = modes
                                            .iter()
                                            .position(|mode| *mode == clip.blend_mode)
                                            .unwrap_or(0);
                                        let next = modes[(index + 1) % modes.len()];
                                        this.execute(
                                            Command::SetBlendMode {
                                                clip_id: clip_id_bl.clone(),
                                                blend_mode: next,
                                            },
                                            cx,
                                        );
                                    }
                                })),
                        ),
                );
                // crop steppers
                column = column.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("crop"),
                );
                let clip_id_cr = clip_id.clone();
                let crop_rows: [(&str, f64); 4] = [
                    ("left", clip.crop.left),
                    ("right", clip.crop.right),
                    ("top", clip.crop.top),
                    ("bottom", clip.crop.bottom),
                ];
                let mut cr_row = h_flex().gap_1().items_center().flex_wrap();
                for (label, value) in crop_rows {
                    let clip_id_a = clip_id_cr.clone();
                    let clip_id_b = clip_id_cr.clone();
                    // crop edges are normalized 0..1 fractions of the source —
                    // stepping by whole pixels here jumped straight past the
                    // valid range and the edit was rejected by validation
                    let step = move |crop: &mut rustcut::model::Crop, delta: f64| {
                        match label {
                            "left" => crop.left = (crop.left + delta).clamp(0.0, 0.9),
                            "right" => crop.right = (crop.right + delta).clamp(0.0, 0.9),
                            "top" => crop.top = (crop.top + delta).clamp(0.0, 0.9),
                            _ => crop.bottom = (crop.bottom + delta).clamp(0.0, 0.9),
                        }
                    };
                    cr_row = cr_row.child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("{} {:.0}%", label, value * 100.0)),
                            )
                            .child(
                                Button::new(format!("crop-dec-{}", label))
                                    .label("-")
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some((_, clip)) = this
                                            .project()
                                            .find_clip(&clip_id_b)
                                            .map(|(t, c)| (t, c.clone()))
                                        {
                                            let mut crop = clip.crop.clone();
                                            step(&mut crop, -0.05);
                                            this.execute(
                                                Command::SetCrop {
                                                    clip_id: clip_id_b.clone(),
                                                    crop,
                                                },
                                                cx,
                                            );
                                        }
                                    })),
                            )
                            .child(
                                Button::new(format!("crop-{}", label))
                                    .label("+")
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some((_, clip)) = this
                                            .project()
                                            .find_clip(&clip_id_a)
                                            .map(|(t, c)| (t, c.clone()))
                                        {
                                            let mut crop = clip.crop.clone();
                                            step(&mut crop, 0.05);
                                            this.execute(
                                                Command::SetCrop {
                                                    clip_id: clip_id_a.clone(),
                                                    crop,
                                                },
                                                cx,
                                            );
                                        }
                                    })),
                            ),
                    );
                }
                column = column.child(cr_row);
                }
                // mask quick add/remove — visual-only
                if !is_audio_clip {
                let clip_id_mk = clip_id.clone();
                let has_mask = clip.mask.is_some();
                let mut mask_row = h_flex().gap_1().items_center().child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("mask"),
                );
                if has_mask {
                    mask_row = mask_row.child(
                        Button::new("mask-remove")
                            .label("remove")
                            .xsmall()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.execute(
                                    Command::SetMask {
                                        clip_id: clip_id_mk.clone(),
                                        mask: None,
                                    },
                                    cx,
                                );
                            })),
                    );
                } else {
                    for (label, kind) in [
                        ("rect", rustcut::model::MaskKind::Rectangle),
                        ("ellipse", rustcut::model::MaskKind::Ellipse),
                        ("linear", rustcut::model::MaskKind::Linear),
                        ("star", rustcut::model::MaskKind::Star),
                        ("heart", rustcut::model::MaskKind::Heart),
                        ("diamond", rustcut::model::MaskKind::Diamond),
                    ] {
                        let clip_id_m = clip_id_mk.clone();
                        mask_row = mask_row.child(
                            Button::new(format!("mask-{}", label))
                                .label(label)
                                .xsmall()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.execute(
                                        Command::SetMask {
                                            clip_id: clip_id_m.clone(),
                                            mask: Some(rustcut::model::Mask {
                                                kind,
                                                x: 0.25,
                                                y: 0.25,
                                                width: 0.5,
                                                height: 0.5,
                                                feather: 0.05,
                                                rotation_degrees: 0.0,
                                                points: Vec::new(),
                                                invert: false,
                                            }),
                                        },
                                        cx,
                                    );
                                })),
                        );
                    }
                }
                column = column.child(mask_row);
                }
                column = column.child(inspector_heading("EFFECTS"));
                column = column.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("{effects_count} effects")),
                );
                let current_effects = clip.effects.clone();
                let clip_id_fx = clip_id.clone();
                let mut fx_list = v_flex().gap_1();
                for effect in &current_effects {
                    let effect_id = effect.id.clone();
                    let clip_id_rm = clip_id_fx.clone();
                    let all = current_effects.clone();
                    // numeric parameter steppers under the effect header
                    let mut param_rows = v_flex().gap_1();
                    if let Some(map) = effect.params.as_object() {
                        for (key, value) in map.iter() {
                            let Some(number) = value.as_f64() else { continue };
                            let key_name = key.clone();
                            let effect_id_p = effect.id.clone();
                            let clip_id_p = clip_id_fx.clone();
                            let effects_base = current_effects.clone();
                            let step = if number.abs() < 2.0 { 0.1 } else { 1.0 };
                            let mut row = h_flex()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .w(px(64.0))
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(key_name.clone()),
                                );
                            for (label, delta) in [("-", -step), ("+", step)] {
                                let key_d = key_name.clone();
                                let effect_id_d = effect_id_p.clone();
                                let clip_id_d = clip_id_p.clone();
                                let _effects_d = effects_base.clone();
                                let fx_kind_d = effect.kind.clone();
                                row = row.child(
                                    Button::new(format!("fxp-{}-{}{}", effect_id_p, key_name, label))
                                        .label(label)
                                        .xsmall()
                                        .ghost()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some((_, clip)) = this
                                                .project()
                                                .find_clip(&clip_id_d)
                                                .map(|(t, c)| (t, c.clone()))
                                            {
                                                let mut effects = clip.effects.clone();
                                                let mut new_value = 0.0;
                                                if let Some(fx) =
                                                    effects.iter_mut().find(|e| e.id == effect_id_d)
                                                    && let Some(obj) = fx.params.as_object_mut() {
                                                        let cur = obj
                                                            .get(&key_d)
                                                            .and_then(|v| v.as_f64())
                                                            .unwrap_or(0.0);
                                                        new_value = cur + delta;
                                                        obj.insert(
                                                            key_d.clone(),
                                                            serde_json::json!(new_value),
                                                        );
                                                    }
                                                this.execute(
                                                    Command::SetEffects {
                                                        clip_id: clip_id_d.clone(),
                                                        effects,
                                                    },
                                                    cx,
                                                );
                                                // when the parameter is keyframed the static
                                                // value is overridden everywhere — stepping
                                                // would look dead. Write the step into the
                                                // keyframe point at the playhead instead,
                                                // matching how setprop handles automation
                                                let kind_key = serde_json::to_value(&fx_kind_d)
                                                    .ok()
                                                    .and_then(|v| v.as_str().map(str::to_owned))
                                                    .unwrap_or_default();
                                                let kf_property =
                                                    format!("effect.{}.{}", kind_key, key_d);
                                                let mut keyframes = clip.keyframes.clone();
                                                if let Some(track) = keyframes
                                                    .iter_mut()
                                                    .find(|track| track.property == kf_property)
                                                {
                                                    let local_time = (this.playhead
                                                        - clip.timeline_start)
                                                        .max(0.0);
                                                    if let Some(point) = track
                                                        .points
                                                        .iter_mut()
                                                        .min_by(|a, b| {
                                                            (a.time - local_time)
                                                                .abs()
                                                                .partial_cmp(
                                                                    &(b.time - local_time).abs(),
                                                                )
                                                                .unwrap_or(std::cmp::Ordering::Equal)
                                                        })
                                                        .filter(|point| {
                                                            (point.time - local_time).abs() < 0.05
                                                        })
                                                    {
                                                        point.value = new_value;
                                                    } else {
                                                        track.points.push(
                                                            rustcut::model::Keyframe {
                                                                time: local_time,
                                                                value: new_value,
                                                                easing: rustcut::model::Easing::Linear,
                                                                bezier: None,
                                                            },
                                                        );
                                                        track.points.sort_by(|a, b| {
                                                            a.time
                                                                .partial_cmp(&b.time)
                                                                .unwrap_or(std::cmp::Ordering::Equal)
                                                        });
                                                    }
                                                    this.execute(
                                                        Command::SetKeyframes {
                                                            clip_id: clip_id_d.clone(),
                                                            keyframes,
                                                        },
                                                        cx,
                                                    );
                                                }
                                            }
                                        })),
                                );
                            }
                            row = row.child(
                                div()
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(format!("{:.2}", number)),
                            );
                            // keyframe diamond for this effect parameter —
                            // the renderer consumes effect.<kind>.<param>
                            // tracks, and preview bakes them per-frame
                            let kind_key = serde_json::to_value(&effect.kind)
                                .ok()
                                .and_then(|v| v.as_str().map(str::to_owned))
                                .unwrap_or_default();
                            let kf_property = format!("effect.{}.{}", kind_key, key_name);
                            let has_kf = clip
                                .keyframes
                                .iter()
                                .any(|track| track.property == kf_property && !track.points.is_empty());
                            let clip_id_k = clip_id_fx.clone();
                            let kf_property_click = kf_property.clone();
                            row = row.child(
                                Button::new(format!("fxkf-{}-{}", effect_id_p, key_name))
                                    .icon(KitIconName::Diamond)
                                    .xsmall()
                                    .when(has_kf, |button| button.primary())
                                    .when(!has_kf, |button| button.ghost())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let clip_id_inner = clip_id_k.clone();
                                        let property_inner = kf_property_click.clone();
                                        this.toggle_keyframe_at_playhead(
                                            &clip_id_inner,
                                            &property_inner,
                                            cx,
                                        );
                                    })),
                            );
                            param_rows = param_rows.child(row);
                        }
                    }
                    fx_list = fx_list.child(
                        v_flex()
                            .gap_1()
                            .child(
                        h_flex()
                            .flex_wrap()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(format!("{:?}", effect.kind)),
                            )
                            .child(
                                Button::new(format!("rmfx-{}", effect_id))
                                    .icon(IconName::Minus)
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let _ = &all;
                                        if let Some((_, clip)) = this
                                            .project()
                                            .find_clip(&clip_id_rm)
                                            .map(|(t, c)| (t, c.clone()))
                                        {
                                            let effects: Vec<_> = clip
                                                .effects
                                                .iter()
                                                .filter(|e| e.id != effect_id)
                                                .cloned()
                                                .collect();
                                            this.execute(
                                                Command::SetEffects {
                                                    clip_id: clip_id_rm.clone(),
                                                    effects,
                                                },
                                                cx,
                                            );
                                        }
                                    })),
                            ),
                        )
                            .child(param_rows),
                    );
                }
                column = column.child(fx_list);
                if clip.asset.media_type == rustcut::model::AssetType::Audio
                    || clip.asset.media_type == rustcut::model::AssetType::Video
                {
                    // CapCut-style voice presets — one click swaps in a
                    // configured effect chain instead of hand-tuning params
                    let presets: Vec<(&str, Vec<(rustcut::model::EffectKind, serde_json::Value)>)> = vec![
                        ("chipmunk", vec![(rustcut::model::EffectKind::PitchShift, serde_json::json!({"semitones": 7.0}))]),
                        ("deep", vec![(rustcut::model::EffectKind::PitchShift, serde_json::json!({"semitones": -5.0}))]),
                        ("robot", vec![
                            (rustcut::model::EffectKind::Bitcrusher, serde_json::json!({"bits": 6.0})),
                            (rustcut::model::EffectKind::Vibrato, serde_json::json!({"frequency": 9.0, "depth": 0.35})),
                        ]),
                        ("radio", vec![
                            (rustcut::model::EffectKind::ParametricEq, serde_json::json!({"frequency": 1500.0, "gain": 9.0, "width": 3.0})),
                            (rustcut::model::EffectKind::Distortion, serde_json::json!({"drive": 8.0})),
                        ]),
                    ];
                    let mut voice_row = h_flex().gap_1().items_center().child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("voice"),
                    );
                    for (label, chain) in presets {
                        let clip_id_vp = clip_id.clone();
                        let chain = chain.clone();
                        voice_row = voice_row.child(
                            Button::new(format!("voice-{}", label))
                                .label(label)
                                .xsmall()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some((_, clip)) = this
                                        .project()
                                        .find_clip(&clip_id_vp)
                                        .map(|(t, c)| (t, c.clone()))
                                    {
                                        let mut effects = clip.effects.clone();
                                        for (kind, params) in chain.clone() {
                                            effects.push(rustcut::model::Effect {
                                                id: format!("fx-{}", uuid_like()),
                                                kind,
                                                enabled: true,
                                                params,
                                            });
                                        }
                                        this.execute(
                                            Command::SetEffects {
                                                clip_id: clip_id_vp.clone(),
                                                effects,
                                            },
                                            cx,
                                        );
                                        this.status = format!("voice preset: {}", label).into();
                                    }
                                })),
                        );
                    }
                    column = column.child(voice_row);
                }
                column = column.child(
                    Button::new("toggle-effect-picker")
                        .icon(if self.show_effect_picker { KitIconName::ChevronDown } else { KitIconName::ChevronRight })
                        .label(if self.show_effect_picker { "hide effect browser" } else { "add effect" })
                        .ghost()
                        .xsmall()
                        .w_full()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_effect_picker = !this.show_effect_picker;
                            cx.notify();
                        })),
                );
                if self.show_effect_picker {
                let mut add_grid = v_flex().gap_1().id("fx-add-list").max_h(px(180.0)).overflow_y_scroll();
                let effect_kinds = if clip.asset.media_type == rustcut::model::AssetType::Audio {
                    rustcut::model::EffectKind::all_audio()
                } else {
                    rustcut::model::EffectKind::all_video()
                };
                for kind in effect_kinds {
                    let kind = kind.clone();
                    let clip_id_add = clip_id_fx.clone();
                    add_grid = add_grid.child(
                        Button::new(format!("addfx-{}", kind.name()))
                            .label(kind.name())
                            .xsmall()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some((_, clip)) =
                                    this.project().find_clip(&clip_id_add).map(|(t, c)| (t, c.clone()))
                                {
                                    let mut effects = clip.effects.clone();
                                    effects.push(rustcut::model::Effect {
                                        id: format!("fx-{}", uuid_like()),
                                        kind: kind.clone(),
                                        enabled: true,
                                        params: rustcut::model::Effect::default_params(&kind),
                                    });
                                    this.execute(
                                        Command::SetEffects {
                                            clip_id: clip_id_add.clone(),
                                            effects,
                                        },
                                        cx,
                                    );
                                }
                            })),
                    );
                }
                column = column.child(add_grid);
                }
            }
        } else {
            let hints = [
                ("click", "select a clip"),
                ("space", "play / pause"),
                ("s", "split at playhead"),
                ("?", "all shortcuts"),
            ];
            let mut empty = v_flex()
                .gap_3()
                .p_3()
                .rounded(px(14.0))
                .bg(theme.secondary.opacity(0.68))
                .border_1()
                .border_color(theme.border.opacity(0.65));
            empty = empty.child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Clip controls appear here"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Select anything in the timeline to edit transform, effects, animation, audio and captions without hunting through menus."),
                    ),
            );
            for (key, action) in hints {
                empty = empty.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(6.0))
                                .bg(theme.background)
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(theme.ring)
                                .child(key.to_string()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(action.to_string()),
                        ),
                );
            }
            empty = empty.child(
                Button::new("empty-add-title")
                    .icon(IconName::Plus)
                    .label(if self.window_width < 760.0 { "Add title" } else { "Add a title at the playhead" })
                    .small()
                    .w_full()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.add_text_at_playhead(cx);
                    })),
            );
            column = column.child(empty);
        }
        column.into_any_element()
    }

    fn timeline_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let compact = self.window_width < 1000.0;
        let ultra_compact = self.window_width < 850.0;
        h_flex()
            .w_full()
            .h(px(38.0))
            .px_2()
            .items_center()
            .gap_1()
            .bg(theme.secondary)
            .border_b_1()
            .border_color(theme.border)
            .when(!compact, |bar| {
                bar.child(
                    div()
                        .px_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground)
                        .child("TIMELINE"),
                )
            })
            .child(
                Button::new("add-video-track")
                    .icon(KitIconName::Plus)
                    .label(if compact { "+vid" } else { "+ video" })
                    .tooltip("add a video track above")
                    .ghost()
                    .xsmall()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.add_track(rustcut::model::TrackKind::Video, cx);
                    })),
            )
            .child(
                Button::new("add-text-clip")
                    .icon(KitIconName::Type)
                    .label(if compact { "+txt" } else { "+ text" })
                    .tooltip("add a text title at the playhead")
                    .ghost()
                    .xsmall()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.add_text_at_playhead(cx);
                    })),
            )
            .child(
                Button::new("add-adjustment-clip")
                    .icon(KitIconName::Sparkles)
                    .label(if compact { "+adj" } else { "+ adjust" })
                    .tooltip("add an adjustment layer — effects grade everything beneath")
                    .ghost()
                    .xsmall()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.add_adjustment_at_playhead(cx);
                    })),
            )
            .child(
                Button::new("add-audio-track")
                    .icon(KitIconName::Music)
                    .label(if compact { "+aud" } else { "+ audio" })
                    .tooltip("add an audio track")
                    .ghost()
                    .xsmall()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.add_track(rustcut::model::TrackKind::Audio, cx);
                    })),
            )
            .child(div().w(px(1.0)).h(px(18.0)).bg(theme.border))
            .child(
                Button::new("transport-split")
                    .icon(KitIconName::Scissors)
                    .label("split")
                    .ghost()
                    .tooltip("split clip at playhead (s)")
                    .xsmall()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.split_at_playhead(cx);
                    })),
            )
            .when(!compact, |bar| {
                bar.child(
                    Button::new("close-gap")
                        .icon(KitIconName::FoldHorizontal)
                        .label("close gap")
                        .tooltip("close the gap before the selected clip")
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_gap_at_playhead(cx);
                        })),
                )
            })
            .child(
                Button::new("snap-toggle")
                    .label(if ultra_compact {
                        "snap"
                    } else if self.snapping_enabled {
                        "snap on"
                    } else {
                        "snap"
                    })
                    .tooltip("snap clips to edges, playhead and markers (n)")
                    .ghost()
                    .xsmall()
                    .when(self.snapping_enabled, |button| button.primary())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.snapping_enabled = !this.snapping_enabled;
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .when(!ultra_compact, |bar| {
                bar.child(
                    Button::new("zoom-out")
                        .icon(IconName::Minus)
                        .tooltip("zoom timeline out (-)")
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.px_per_second = (this.px_per_second / 1.25).max(10.0);
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::new("zoom-fit")
                    .icon(IconName::Maximize)
                    .tooltip("zoom timeline to fit (ctrl-0)")
                    .ghost()
                    .xsmall()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.zoom_timeline_to_fit();
                        cx.notify();
                    })),
            )
            .when(!ultra_compact, |bar| {
                bar.child(
                    Button::new("zoom-in")
                        .icon(IconName::Plus)
                        .tooltip("zoom timeline in (=)")
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.px_per_second = (this.px_per_second * 1.25).min(400.0);
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::new("aspect-preset")
                    .icon(KitIconName::Ratio)
                    .when(!compact, |button| {
                        button.label(format!(
                            "{}×{}",
                            self.project().canvas.width,
                            self.project().canvas.height,
                        ))
                    })
                    .tooltip("canvas aspect ratio")
                    .ghost()
                    .xsmall()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cycle_aspect(cx);
                    })),
            )
    }

    /// Timeline canvas: ruler, track headers, clip rectangles, playhead.
    ///
    /// Interaction model: clips are hit-tested in timeline time, not
    /// pixels — the horizontal scroll offset and zoom are folded into a
    /// single time = (x - scroll_offset) / px_per_second mapping at the
    /// event edge, so every downstream gesture (drag, trim, marquee)
    /// works in seconds and never rescales. Drag state carries the grab
    /// offset inside the clip; a drag is one undo step total because the
    /// command executes once at pointer-up, not continuously during
    /// motion (visual feedback during the drag is ephemeral paint only).
    fn timeline(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let timeline_toolbar = self.timeline_toolbar(cx);
        let theme = cx.theme();
        let px_per_second = self.px_per_second;
        let scroll = self.timeline_scroll;
        let track_header_width = self.track_header_width();
        let viewport = (self.window_width - self.media_bin_width() - self.inspector_width() - track_header_width - 60.0)
            .max(160.0);
        let track_height = 44.0_f32;
        let duration = self.duration();

        // Ruler: per-second ticks with labels, click to scrub.
        let tick_color = theme.muted_foreground;
        let mut ruler_marks = div().relative().w_full().h_full();
        let mark_step = if px_per_second >= 60.0 {
            1.0_f64
        } else if px_per_second >= 25.0 {
            2.0
        } else {
            5.0
        };
        let mut mark_time = (scroll / px_per_second).floor().max(0.0) as f64;
        while mark_time <= duration + 0.5 {
            let x = (mark_time as f32) * px_per_second - scroll;
            if x > viewport {
                break;
            }
            ruler_marks = ruler_marks
                .child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(10.0))
                        .w(px(1.0))
                        .h(px(10.0))
                        .bg(tick_color),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(x + 3.0))
                        .top(px(0.0))
                        .text_xs()
                        .text_color(tick_color)
                        .child(if mark_time >= 60.0 {
                            format!("{}:{:02}", (mark_time / 60.0).floor() as u32, mark_time % 60.0)
                        } else {
                            format!("{mark_time:.0}s")
                        }),
                );
            mark_time += mark_step;
        }
        for marker in self.project().markers.clone() {
            let x = (marker.time as f32) * px_per_second - scroll;
            if x < -4.0 || x > viewport {
                continue;
            }
            let marker_id = marker.id.clone();
            ruler_marks = ruler_marks.child(
                div()
                    .id(format!("marker-{}", marker.id))
                    .absolute()
                    .left(px(x - 3.0))
                    .top(px(2.0))
                    .w(px(7.0))
                    .h(px(7.0))
                    .rounded(px(3.0))
                    .bg(theme.ring)
                    // right-click removes the marker — the only way to get
                    // rid of one, so it has to be discoverable-by-click
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, _, cx| {
                            this.execute(
                                Command::RemoveMarker {
                                    marker_id: marker_id.clone(),
                                },
                                cx,
                            );
                            this.status = "marker removed".into();
                        }),
                    ),
            );
        }
        // playhead marker in the ruler itself: a bright tick + small flag so
        // the position reads even when the track rows are scrolled away
        let playhead_x = (self.playhead as f32) * px_per_second - scroll;
        if playhead_x >= 0.0 && playhead_x <= viewport {
            ruler_marks = ruler_marks
                .child(
                    div()
                        .absolute()
                        .left(px(playhead_x - 4.0))
                        .top(px(0.0))
                        .w(px(9.0))
                        .h(px(5.0))
                        .rounded(px(3.0))
                        .bg(theme.ring),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(playhead_x))
                        .top(px(5.0))
                        .w(px(1.0))
                        .h(px(17.0))
                        .bg(theme.ring),
                );
        }
        let ruler_entity = cx.entity();
        let ruler_inner = div()
            .id("ruler")
            .flex_1()
            .h(px(22.0))
            .bg(theme.secondary)
            .border_b_1()
            .border_color(theme.border)
            .child(ruler_marks)
            .on_prepaint(move |bounds, _window, cx| {
                ruler_entity.update(cx, |state, _| {
                    state.ruler_bounds = Some(bounds);
                })
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.scrubbing = true;
                    if let Some(bounds) = this.ruler_bounds {
                        let local_x: f32 = (event.position.x - bounds.origin.x).into();
                        this.scrub_to(((local_x + this.timeline_scroll) / px_per_second) as f64, cx);
                    }
                }),
            );
        let ruler = h_flex()
            .w_full()
            .child(div().w(px(track_header_width)).h_full().bg(theme.secondary).border_b_1().border_color(theme.border))
            .child(ruler_inner);

        // Clip rows: absolutely positioned blocks per track.
        let mut rows = v_flex().flex_1().w_full();
        for (track_index, track) in self.project().tracks.iter().enumerate() {
            let mut row = div()
                .id(("track", track_index))
                .relative()
                .w_full()
                .h(px(track_height))
                .border_b_1()
                .border_color(theme.border)
                .bg(theme.background)
;
            for clip in &track.clips {
                let left = (clip.timeline_start as f32) * px_per_second - scroll;
                let width = ((clip.duration as f32) * px_per_second).max(4.0);
                if left + width < 0.0 || left > viewport {
                    continue;
                }
                let offline = self.offline_media.contains(&clip.asset.path);
                let clip_tint = clip.color.as_deref().and_then(|hex| {
                    let hex = hex.trim_start_matches('#');
                    if hex.len() == 6 {
                        let r = u32::from_str_radix(&hex[0..2], 16).ok()?;
                        let g = u32::from_str_radix(&hex[2..4], 16).ok()?;
                        let b = u32::from_str_radix(&hex[4..6], 16).ok()?;
                        // monochrome UI: user color labels collapse to their
                        // perceived luminance, so differently-labeled clips
                        // still read as distinct shades of gray
                        let (rf, gf, bf) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
                        let luma = (0.2126 * rf + 0.7152 * gf + 0.0722 * bf) * 0.12 + 0.035;
                        Some(hsla(0.0, 0.0, luma, 1.0))
                    } else {
                        None
                    }
                });
                let color = if offline {
                    // missing source media renders as a dark shade with a
                    // bright border, like CapCut/iMovie offline placeholders
                    hsla(0.0, 0.0, 0.075, 1.0)
                } else if let Some(tint) = clip_tint {
                    tint
                } else {
                    match clip.asset.media_type {
                        AssetType::Video => hsla(0.56, 0.34, 0.27, 1.0),
                        AssetType::Audio => hsla(0.39, 0.44, 0.25, 1.0),
                        AssetType::Image => hsla(0.72, 0.30, 0.30, 1.0),
                        AssetType::Text => hsla(0.12, 0.52, 0.30, 1.0),
                        AssetType::Generated => hsla(0.49, 0.36, 0.27, 1.0),
                        AssetType::Compound => hsla(0.62, 0.34, 0.28, 1.0),
                        AssetType::Lottie => hsla(0.83, 0.32, 0.31, 1.0),
                    }
                };
                let selected = self.multi_selection.iter().any(|id| id == &clip.id)
                    || self.selected_clip.as_deref() == Some(clip.id.as_str());
                let clip_id = clip.id.clone();
                let clip_id_ctx = clip_id.clone();
                row = row.child(
                    div()
                        .id(format!("clip-{}", clip.id))
                        .absolute()
                        .left(px(left))
                        .top(px(4.0))
                        .w(px(width))
                        .h(px(track_height - 8.0))
                        .rounded(px(9.0))
                        .bg(color)
                        .border_1()
                        .border_color(if offline {
                            hsla(0.0, 0.58, 0.42, 1.0)
                        } else if selected {
                            theme.ring
                        } else {
                            hsla(0.0, 0.0, 0.0, 0.0)
                        })
                        .px_1()
                        .text_xs()
                        .text_color(theme.foreground)
                        .overflow_hidden()
                        .when(
                            clip.asset.media_type == AssetType::Audio,
                            |el| {
                                if let Some(Some(source)) =
                                    self.waveforms.get(&clip.asset.path).cloned()
                                {
                                    el.child(
                                        img(source)
                                            .absolute()
                                            .left(px(0.0))
                                            .top(px(0.0))
                                            .w(px(width))
                                            .h(px(track_height - 8.0)),
                                    )
                                } else {
                                    el
                                }
                            },
                        )
                        .when(
                            matches!(clip.asset.media_type, AssetType::Video | AssetType::Image),
                            |el| {
                                if let Some(Some((strip_stride, frames))) =
                                    self.filmstrips.get(&clip.asset.path).cloned()
                                {
                                    let mut strip = div()
                                        .absolute()
                                        .left(px(0.0))
                                        .top(px(0.0))
                                        .w_full()
                                        .h_full();
                                    let seconds = clip.duration.ceil() as usize;
                                    for second in 0..seconds.max(1) {
                                        let offset = second as f64 * clip.speed.max(0.01);
                                        let source_time = if clip.reverse {
                                            // reversed clips play the tail first
                                            (clip.source_in + clip.duration * clip.speed - offset)
                                                .max(0.0)
                                        } else {
                                            clip.source_in + offset
                                        };
                                        let frame_index = ((source_time / strip_stride).floor() as usize)
                                            .min(frames.len().saturating_sub(1));
                                        let x = second as f32 * px_per_second;
                                        if x >= width {
                                            break;
                                        }
                                        strip = strip.child(
                                            img(frames[frame_index].clone())
                                                .absolute()
                                                .left(px(x))
                                                .top(px(0.0))
                                                .w(px(px_per_second))
                                                .h(px(track_height - 8.0))
                                                .object_fit(gpui::ObjectFit::Cover),
                                        );
                                    }
                                    el.child(strip)
                                } else {
                                    el
                                }
                            },
                        )
                        .child(
                            div()
                                .px_1()
                                .rounded(px(7.0))
                                .bg(hsla(0.0, 0.0, 0.0, 0.55))
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .overflow_hidden()
                                .child(if offline {
                                    format!("{} (offline)", clip.name)
                                } else {
                                    clip.name.clone()
                                }),
                        )
                        .when(!clip.keyframes.is_empty(), |el| {
                            let mut marks = div().absolute().left(px(0.0)).bottom(px(1.0)).w_full().h(px(5.0));
                            for track in &clip.keyframes {
                                for point in &track.points {
                                    let kx = (point.time as f32) * px_per_second;
                                    if kx >= 0.0 && kx < width {
                                        marks = marks.child(
                                            div()
                                                .absolute()
                                                .left(px(kx))
                                                .top(px(0.0))
                                                .w(px(4.0))
                                                .h(px(4.0))
                                                .rounded(px(3.0))
                                                .bg(theme.ring),
                                        );
                                    }
                                }
                            }
                            el.child(marks)
                        })
                        .when(clip.transition_out.is_some(), |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .right(px(2.0))
                                    .top(px(2.0))
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded(px(3.0))
                                    .bg(theme.ring),
                            )
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                let ctrl = event.modifiers.control;
                                if ctrl {
                                    if let Some(pos) = this
                                        .multi_selection
                                        .iter()
                                        .position(|id| id == &clip_id)
                                    {
                                        this.multi_selection.remove(pos);
                                    } else {
                                        this.multi_selection.push(clip_id.clone());
                                    }
                                } else {
                                    this.multi_selection = vec![clip_id.clone()];
                                    this.expand_selection_with_groups();
                                }
                                this.selected_clip = Some(clip_id.clone());
                                let mut clip_width = width;
                                let mut clip_left = left;
                                if let Some((_, clip)) = this.project().find_clip(&clip_id) {
                                    let opacity = clip.opacity as f32;
                                    let volume = clip.volume as f32;
                                    clip_width = (clip.duration as f32) * px_per_second;
                                    clip_left = (clip.timeline_start as f32) * px_per_second;
                                    this.opacity_slider.update(cx, |state, cx| {
                                        state.set_value(opacity, window, cx);
                                    });
                                    this.volume_slider.update(cx, |state, cx| {
                                        state.set_value(volume, window, cx);
                                    });
                                    if let Some(text) = &clip.text_content {
                                        let text = text.clone();
                                        this.text_input_clip = Some(clip_id.clone());
                                        let current = this.text_input.read(cx).value().to_string();
                                        if current != text {
                                            this.text_input.update(cx, |state, cx| {
                                                state.set_value(text, window, cx);
                                            });
                                        }
                                    } else {
                                        this.text_input_clip = None;
                                    }
                                }
                                // double-click a compound clip opens its nested
                                // project for editing — the way back is ctrl+o
                                let is_compound = this
                                    .project()
                                    .find_clip(&clip_id)
                                    .map(|(_, c)| c.asset.media_type == AssetType::Compound)
                                    .unwrap_or(false);
                                if is_compound {
                                    let now = std::time::Instant::now();
                                    let double = this
                                        .last_clip_click
                                        .as_ref()
                                        .map(|(id, at)| id == &clip_id && now.duration_since(*at).as_millis() < 450)
                                        .unwrap_or(false);
                                    this.last_clip_click = Some((clip_id.clone(), now));
                                    if double
                                        && let Some((_, clip)) = this.project().find_clip(&clip_id) {
                                            let nested = clip.asset.path.clone();
                                            this.last_clip_click = None;
                                            this.open_project_path(&nested, cx);
                                            cx.stop_propagation();
                                            return;
                                        }
                                }
                                if let Some(bounds) = this.timeline_bounds {
                                    let local_x: f32 = (event.position.x - bounds.origin.x).into();
                                    let within_clip = local_x - clip_left;
                                    if within_clip < 8.0 && clip_width > 24.0 {
                                        this.trimming_clip =
                                            Some((clip_id.clone(), TrimSide::Start));
                                    } else if within_clip > clip_width - 8.0 && clip_width > 24.0 {
                                        this.trimming_clip =
                                            Some((clip_id.clone(), TrimSide::End));
                                    } else {
                                        this.dragging_clip =
                                            Some((clip_id.clone(), ((local_x + this.timeline_scroll) / px_per_second) as f64));
                                    }
                                }
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                this.selected_clip = Some(clip_id_ctx.clone());
                                if !this.multi_selection.iter().any(|id| id == &clip_id_ctx) {
                                    this.multi_selection = vec![clip_id_ctx.clone()];
                                }
                                this.context_menu = Some((
                                    event.position.x.into(),
                                    event.position.y.into(),
                                    clip_id_ctx.clone(),
                                ));
                                cx.notify();
                            }),
                        ),
                );
            }
            rows = rows.child(row);
        }

        // Playhead line across the whole timeline area.
        let playhead_x = (self.playhead as f32) * px_per_second - scroll;
        let duration_width = (duration as f32) * px_per_second + 200.0;

        v_flex()
            .h_full()
            .w_full()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(timeline_toolbar)
            .child(ruler)
            .child({
                let rows_entity = cx.entity();
                let compact_headers = track_header_width < TRACK_HEADER_WIDTH;
                let mut headers = v_flex().w(px(track_header_width)).flex_none();
                for track in &self.project().tracks {
                    let track_id = track.id.clone();
                    let muted = track.muted;
                    let visible = track.visible;
                    let locked_t = track.locked;
                    headers = headers.child(
                        v_flex()
                            .w_full()
                            .h(px(track_height))
                            .px_1()
                            .gap(px(2.0))
                            .justify_center()
                            .border_b_1()
                            .border_color(theme.border)
                            .bg(theme.sidebar)
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.secondary_foreground)
                                            .whitespace_nowrap()
                                            .overflow_hidden()
                                            .child(track.name.clone()),
                                    )
                                    .child(
                                        Button::new(format!("track-more-{}", track.id))
                                            .icon(KitIconName::EllipsisVertical)
                                            .tooltip("track actions")
                                            .ghost()
                                            .xsmall()
                                            .on_click(cx.listener({
                                                let track_id = track_id.clone();
                                                move |this, event, _, cx| {
                                                    let (x, y) = match event {
                                                        ClickEvent::Mouse(mouse) => (
                                                            mouse.up.position.x.into(),
                                                            mouse.up.position.y.into(),
                                                        ),
                                                        _ => (140.0, 120.0),
                                                    };
                                                    this.track_menu = Some((x, y, track_id.clone()));
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                }
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap(px(1.0))
                                    .items_center()
                                    .child(
                                Button::new(format!("mute-{}", track.id))
                                    .icon(if muted { KitIconName::VolumeX } else { KitIconName::Volume2 })
                                    .tooltip("mute track audio")
                                    .xsmall()
                                    .when(muted, |b| b.primary())
                                    .on_click(cx.listener({
                                        let track_id = track_id.clone();
                                        move |this, _, _, cx| {
                                            let current = this
                                                .project()
                                                .tracks
                                                .iter()
                                                .find(|t| t.id == track_id)
                                                .map(|t| t.muted)
                                                .unwrap_or(false);
                                            this.execute(
                                                Command::SetTrackMuted {
                                                    track_id: track_id.clone(),
                                                    muted: !current,
                                                },
                                                cx,
                                            );
                                        }
                                    })),
                            )
                            // visibility gates visual layer collection only —
                            // on audio tracks it is a no-op, so the header
                            // skips it and the row fits the 190px rail
                            .when(track.kind != rustcut::model::TrackKind::Audio, |row| {
                                row.child(
                                Button::new(format!("vis-{}", track.id))
                                    .icon(if visible { KitIconName::Eye } else { KitIconName::EyeOff })
                                    .tooltip("show / hide track")
                                    .xsmall()
                                    .when(!visible, |b| b.primary())
                                    .on_click(cx.listener({
                                        let track_id = track_id.clone();
                                        move |this, _, _, cx| {
                                            let current = this
                                                .project()
                                                .tracks
                                                .iter()
                                                .find(|t| t.id == track_id)
                                                .map(|t| t.visible)
                                                .unwrap_or(true);
                                            this.execute(
                                                Command::SetTrackVisible {
                                                    track_id: track_id.clone(),
                                                    visible: !current,
                                                },
                                                cx,
                                            );
                                        }
                                    })),
                                )
                            })
                            .when(track.kind == rustcut::model::TrackKind::Audio, |row| {
                                // track volume: quick cycle through the
                                // musically useful levels, showing the
                                // current percentage
                                let track_id_vol = track_id.clone();
                                let volume = track.volume;
                                row.child(
                                    Button::new(format!("tvol-{}", track_id.clone()))
                                        // full rails show percent; compact rails use a
                                        // short multiplier so the row still fits
                                        .label(if compact_headers {
                                            format!("{:.1}x", volume).replace(".0x", "x")
                                        } else {
                                            format!("{}%", (volume * 100.0).round() as i32)
                                        })
                                        .xsmall()
                                        .when((volume - 1.0).abs() > 0.01, |b| b.primary())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let current = this
                                                .project()
                                                .tracks
                                                .iter()
                                                .find(|t| t.id == track_id_vol)
                                                .map(|t| t.volume)
                                                .unwrap_or(1.0);
                                            let next = if current > 1.2 {
                                                0.25
                                            } else if current < 0.4 {
                                                0.5
                                            } else if current < 0.7 {
                                                1.0
                                            } else {
                                                1.5
                                            };
                                            this.execute(
                                                Command::SetTrackVolume {
                                                    track_id: track_id_vol.clone(),
                                                    volume: next,
                                                },
                                                cx,
                                            );
                                        })),
                                )
                            })
                            .child(
                                Button::new(format!("lock-{}", track.id))
                                    .icon(if locked_t { KitIconName::Lock } else { KitIconName::LockOpen })
                                    .tooltip("lock track against edits")
                                    .xsmall()
                                    .when(locked_t, |b| b.primary())
                                    .on_click(cx.listener({
                                        let track_id = track_id.clone();
                                        move |this, _, _, cx| {
                                            let current = this
                                                .project()
                                                .tracks
                                                .iter()
                                                .find(|t| t.id == track_id)
                                                .map(|t| t.locked)
                                                .unwrap_or(false);
                                            this.execute(
                                                Command::SetTrackLocked {
                                                    track_id: track_id.clone(),
                                                    locked: !current,
                                                },
                                                cx,
                                            );
                                        }
                                    })),
                            )

                            ),
                    );
                }
                h_flex().flex_1().w_full().child(headers).child(
                div()
                    .id("timeline-rows")
                    .relative()
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                        let delta = event.delta.pixel_delta(px(20.0));
                        let dy: f32 = delta.y.into();
                        let dx: f32 = delta.x.into();
                        if event.modifiers.control {
                            // editor convention: ctrl+wheel zooms the timeline
                            let factor = if dy + dx > 0.0 { 1.15 } else { 1.0 / 1.15 };
                            this.px_per_second = (this.px_per_second * factor).clamp(10.0, 640.0);
                        } else {
                            // vertical wheel scrolls horizontally in NLEs
                            this.timeline_scroll =
                                (this.timeline_scroll - dy - dx).max(0.0);
                        }
                        cx.notify();
                    }))
                    .on_prepaint(move |bounds, _window, cx| {
                        rows_entity.update(cx, |state, _| {
                            state.timeline_bounds = Some(bounds);
                        })
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            // possible marquee start — if a clip under the
                            // cursor claims the drag instead, dragging_clip
                            // becomes Some and the marquee never engages
                            this.press_pos = Some((event.position.x.into(), event.position.y.into()));
                            eprintln!("marquee press at {:?}", this.press_pos);
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                        // marquee rubber-band: a drag that no clip or trim
                        // handle claimed is a band select. mouse-down never
                        // reaches the rows area through the scrollable
                        // wrapper, so the press is detected here from the
                        // move event's pressed-button state instead
                        if this.dragging_clip.is_none()
                            && this.trimming_clip.is_none()
                            && !this.scrubbing
                            && event.pressed_button == Some(MouseButton::Left)
                        {
                            let x1: f32 = event.position.x.into();
                            let y1: f32 = event.position.y.into();
                            if this.press_pos.is_none() {
                                this.press_pos = Some((x1, y1));
                            }
                            if let Some((px0, py0)) = this.press_pos
                                && (x1 - px0).abs() + (y1 - py0).abs() > 6.0
                            {
                                this.marquee = Some((px0, py0, x1, y1));
                                cx.notify();
                                return;
                            }
                        }
                        // pressed_button is unreliable mid-drag in this gpui
                        // build (drops to None on some moves) — once a band
                        // is active, keep updating it until mouse-up
                        if let Some((px0, py0, _, _)) = this.marquee {
                            let x1: f32 = event.position.x.into();
                            let y1: f32 = event.position.y.into();
                            this.marquee = Some((px0, py0, x1, y1));
                            cx.notify();
                            return;
                        }
                        // iMovie-style skimming: hovering the timeline while paused
                        // moves the playhead to the hovered time
                        if !this.playing
                            && !this.scrubbing
                            && this.marquee.is_none()
                            && event.pressed_button.is_none()
                            && this.dragging_clip.is_none()
                            && this.trimming_clip.is_none()
                            && let Some(bounds) = this.timeline_bounds {
                                let within_x = event.position.x >= bounds.origin.x
                                    && event.position.x <= bounds.origin.x + bounds.size.width;
                                let within_y = event.position.y >= bounds.origin.y
                                    && event.position.y <= bounds.origin.y + bounds.size.height;
                                if within_x && within_y {
                                    let local_x: f32 =
                                        (event.position.x - bounds.origin.x).into();
                                    let time =
                                        ((local_x + this.timeline_scroll) / px_per_second) as f64;
                                    if (time - this.playhead).abs() > 0.001 {
                                        this.scrub_to(time, cx);
                                    }
                                }
                            }
                        if this.scrubbing && this.dragging_clip.is_none() && this.trimming_clip.is_none() {
                            if let Some(bounds) = this.timeline_bounds {
                                let local_x: f32 = (event.position.x - bounds.origin.x).into();
                                this.scrub_to(
                                    ((local_x + this.timeline_scroll) / px_per_second) as f64,
                                    cx,
                                );
                            }
                            return;
                        }
                        if let Some((clip_id, side)) = this.trimming_clip.clone() {
                            let Some(bounds) = this.timeline_bounds else {
                                return;
                            };
                            let Some((_, clip)) = this
                                .project()
                                .find_clip(&clip_id)
                                .map(|(t, c)| (t.id.clone(), c.clone()))
                            else {
                                this.trimming_clip = None;
                                return;
                            };
                            let local_x: f32 = (event.position.x - bounds.origin.x).into();
                            let raw_cursor_time =
                                ((local_x + this.timeline_scroll) / px_per_second) as f64;
                            let cursor_time = if this.snapping_enabled {
                                snap_time(
                                    this.project(),
                                    raw_cursor_time,
                                    &clip_id,
                                    8.0 / px_per_second as f64,
                                    this.playhead,
                                )
                            } else {
                                raw_cursor_time
                            };
                            let (new_start, new_end) = match side {
                                TrimSide::Start => (
                                    cursor_time
                                        .max(0.0)
                                        .min(clip.timeline_start + clip.duration - 0.1),
                                    clip.timeline_start + clip.duration,
                                ),
                                TrimSide::End => (
                                    clip.timeline_start,
                                    cursor_time.max(clip.timeline_start + 0.1),
                                ),
                            };
                            this.execute(
                                Command::TrimClip {
                                    clip_id,
                                    new_timeline_start: new_start,
                                    new_end,
                                },
                                cx,
                            );
                            return;
                        }
                        let Some((clip_id, grab_time)) = this.dragging_clip.clone() else {
                            return;
                        };
                        let Some(bounds) = this.timeline_bounds else {
                            return;
                        };
                        let Some((_, clip)) = this.project().find_clip(&clip_id).map(|(t, c)| (t.id.clone(), c.clone())) else {
                            this.dragging_clip = None;
                            return;
                        };
                        let local_x: f32 = (event.position.x - bounds.origin.x).into();
                        let cursor_time =
                            ((local_x + this.timeline_scroll) / px_per_second) as f64;
                        let grab_offset = grab_time - clip.timeline_start;
                        let new_start = (cursor_time - grab_offset).max(0.0);
                        if (new_start - clip.timeline_start).abs() > 0.001 {
                            let threshold = if this.snapping_enabled {
                                8.0 / px_per_second as f64
                            } else {
                                0.0
                            };
                            let snapped = snap_time(
                                this.project(),
                                new_start,
                                &clip_id,
                                threshold,
                                this.playhead,
                            );
                            // also try aligning the clip END to edges
                            let end = snapped + clip.duration;
                            let snapped_end = snap_time(
                                this.project(),
                                end,
                                &clip_id,
                                threshold,
                                this.playhead,
                            );
                            let final_start = if (snapped_end - end).abs() < (snapped - new_start).abs()
                            {
                                (snapped_end - clip.duration).max(0.0)
                            } else {
                                snapped
                            };
                            // vertical position picks the target track row;
                            // only type-compatible tracks are eligible
                            let local_y: f32 = (event.position.y - bounds.origin.y).into();
                            let row_index = (local_y / 44.0).floor().max(0.0) as usize;
                            let clip_is_audio = clip.asset.media_type == rustcut::model::AssetType::Audio;
                            let current_track = clip_track(this, &clip_id);
                            let track_id = this
                                .project()
                                .tracks
                                .get(row_index)
                                .filter(|t| {
                                    (t.kind == rustcut::model::TrackKind::Audio) == clip_is_audio
                                })
                                .map(|t| t.id.clone())
                                .unwrap_or(current_track);
                            // surface the snap target while dragging — the
                            // vertical line is the feedback that the drop is
                            // aligned to an edge/marker/playhead
                            this.snap_line = if (final_start - new_start).abs() > 0.0005 {
                                Some(final_start)
                            } else {
                                None
                            };
                            let delta = final_start - clip.timeline_start;
                            this.execute(
                                Command::MoveClip {
                                    clip_id: clip_id.clone(),
                                    target_track_id: track_id,
                                    new_start: final_start,
                                },
                                cx,
                            );
                            // group drag: every other selected clip follows by the same delta
                            if this.multi_selection.len() > 1
                                && this.multi_selection.iter().any(|id| id == &clip_id)
                            {
                                let followers: Vec<(String, f64)> = this
                                    .multi_selection
                                    .iter()
                                    .filter(|id| **id != clip_id)
                                    .filter_map(|id| {
                                        this.project()
                                            .find_clip(id)
                                            .map(|(_, c)| (id.clone(), c.timeline_start))
                                    })
                                    .collect();
                                for (follower_id, start) in followers {
                                    let follower_track = clip_track(this, &follower_id);
                                    this.execute(
                                        Command::MoveClip {
                                            clip_id: follower_id,
                                            target_track_id: follower_track,
                                            new_start: (start + delta).max(0.0),
                                        },
                                        cx,
                                    );
                                }
                            }
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            if this.marquee.is_some() {
                                this.finish_marquee_selection(cx);
                                return;
                            }
                            this.press_pos = None;
                            let ended_drag = this.dragging_clip.take().is_some();
                            this.snap_line = None;
                            let ended_trim = this.trimming_clip.take().is_some();
                            this.scrubbing = false;
                            if ended_drag || ended_trim {
                                this.preview_at = -1.0;
                                this.render_preview_frame(cx);
                                cx.notify();
                            }
                        }),
                    )
                    .child(rows)
                    .child(
                        div()
                            .absolute()
                            .left(px(playhead_x))
                            .top(px(0.0))
                            .w(px(2.0))
                            .h_full()
                            .bg(theme.ring),
                    )
                    // rubber band while marquee-selecting
                    .when_some(self.marquee, |el, (x0, y0, x1, y1)| {
                        let bx: f32 = self.timeline_bounds.map(|b| b.origin.x.into()).unwrap_or(0.0);
                        let by: f32 = self.timeline_bounds.map(|b| b.origin.y.into()).unwrap_or(0.0);
                        let left = (x0 - bx).min(x1 - bx);
                        let top = (y0 - by).min(y1 - by);
                        let w = (x1 - x0).abs().max(1.0);
                        let h = (y1 - y0).abs().max(1.0);
                        el.child(
                            div()
                                .absolute()
                                .left(px(left))
                                .top(px(top))
                                .w(px(w))
                                .h(px(h))
                                .bg(theme.ring.alpha(0.10))
                                .border_1()
                                .border_color(theme.ring.alpha(0.65)),
                        )
                    })
                    // snap feedback while dragging: a cyan line at the edge
                    // the clip is currently aligned to
                    .when_some(self.snap_line, |el, snap_time_pos| {
                        let snap_x = (snap_time_pos as f32) * px_per_second - scroll;
                        el.child(
                            div()
                                .absolute()
                                .left(px(snap_x))
                                .top(px(0.0))
                                .w(px(1.0))
                                .h_full()
                                .bg(theme.ring.alpha(0.55)),
                        )
                    }),
                )
            })
            .child(
                div()
                    .w(px(duration_width.min(viewport)))
                    .h(px(1.0))
                    .invisible(),
            )
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let clips: usize = self.project().tracks.iter().map(|t| t.clips.len()).sum();
        let summary = format!(
            "{} clips · {:.1}s · {}×{}",
            clips,
            self.duration(),
            self.project().canvas.width,
            self.project().canvas.height,
        );
        let export_label = self.export_progress.as_ref().map(|progress| {
            format!(
                "{} {:.0}%",
                progress.stage(),
                progress.fraction() * 100.0
            )
        });
        h_flex()
            .w_full()
            .h(px(28.0))
            .px_3()
            .gap_2()
            .items_center()
            .bg(theme.title_bar)
            .border_t_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(if self.status.is_empty() {
                        format!("{} — {}", self.project().name, summary).into()
                    } else {
                        self.status.clone()
                    }),
            )
            .when_some(export_label, |bar, label| {
                bar.child(
                    div()
                        .px_2()
                        .py(px(2.0))
                        .rounded(px(7.0))
                        .bg(theme.accent.opacity(0.18))
                        .text_xs()
                        .text_color(theme.ring)
                        .child(format!("exporting · {label}")),
                )
                .child(
                    Button::new("status-cancel-export")
                        .label("cancel")
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_export(cx);
                        })),
                )
            })
            .when(self.export_progress.is_none(), |bar| {
                bar.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .whitespace_nowrap()
                        .child(summary),
                )
            })
    }

}

impl Render for Studio {
    // Root layout: topbar over a three-column workspace (media bin /
    // preview+timeline / inspector) with overlays (settings, help,
    // context menus) absolutely positioned last so they paint on top.
    // Everything re-renders from `self` every frame — there is no local
    // widget state to sync, which is why undo can restore the entire
    // project and the UI simply reflects it.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // keep the rename input bound to the selected clip no matter how the
        // selection changed (click, control channel, undo) — otherwise it
        // either edits the wrong clip or shows a stale name
        let selected = self.selected_clip.clone();
        if selected != self.rename_input_clip {
            let name = selected
                .as_deref()
                .and_then(|id| self.project().find_clip(id))
                .map(|(_, clip)| {
                    if clip.name.is_empty() {
                        clip.id.clone()
                    } else {
                        clip.name.clone()
                    }
                })
                .unwrap_or_default();
            self.rename_input_clip = selected;
            let current = self.rename_input.read(cx).value().to_string();
            if current != name {
                self.rename_input.update(cx, |state, cx| {
                    state.set_value(name, window, cx);
                });
            }
        }

        // Text content needs the same centralized synchronization as the
        // clip name: selection can come from the control channel, undo,
        // keyboard flow, or a compound-project return rather than only from
        // the timeline click handler.
        let selected_text_clip = self
            .selected_clip
            .clone()
            .filter(|id| {
                self.project()
                    .find_clip(id)
                    .is_some_and(|(_, clip)| clip.text_content.is_some())
            });
        if selected_text_clip != self.text_input_clip {
            self.text_input_clip = selected_text_clip;
        }
        if let Some(clip_id) = self.text_input_clip.clone() {
            let value = self
                .project()
                .find_clip(&clip_id)
                .and_then(|(_, clip)| clip.text_content.clone())
                .unwrap_or_default();
            let current = self.text_input.read(cx).value().to_string();
            if current != value {
                self.text_input.update(cx, |state, cx| {
                    state.set_value(value, window, cx);
                });
            }
        }

        let theme = cx.theme();
        let width: f32 = window.bounds().size.width.into();
        self.window_width = width;
        let height: f32 = window.bounds().size.height.into();
        self.window_height = height;
        let mut missing = Vec::new();
        let mut missing_video = Vec::new();
        for track in &self.project().tracks {
            for clip in &track.clips {
                if clip.asset.media_type == AssetType::Audio
                    && !self.waveforms.contains_key(&clip.asset.path)
                {
                    missing.push(clip.asset.path.clone());
                }
                if matches!(clip.asset.media_type, AssetType::Video | AssetType::Image)
                    && !self.filmstrips.contains_key(&clip.asset.path)
                {
                    missing_video.push(clip.asset.path.clone());
                }
            }
        }
        for asset in &self.project().media_pool {
            if matches!(asset.media_type, AssetType::Video | AssetType::Image)
                && !self.filmstrips.contains_key(&asset.path)
            {
                missing_video.push(asset.path.clone());
            }
        }
        let mut offline_paths = std::collections::HashSet::new();
        for track in &self.project().tracks {
            for clip in &track.clips {
                if matches!(clip.asset.media_type, AssetType::Video | AssetType::Audio)
                    && !std::path::Path::new(&clip.asset.path).exists()
                {
                    offline_paths.insert(clip.asset.path.clone());
                }
            }
        }
        let offline_count = offline_paths.len();
        self.offline_media = offline_paths;
        if offline_count > 0 && !self.status.starts_with("offline media") {
            self.status = format!(
                "offline media: {} clip(s) reference missing files",
                offline_count
            )
            .into();
        }
        missing_video.sort();
        missing_video.dedup();
        for path in missing_video {
            // compounds decode through their pre-rendered cache mp4
            let Some(decode_path) = decode_input_path(&path) else {
                // cache render missing — kick it off in the background once
                if !self.filmstrip_pending.contains(&path) {
                    self.filmstrip_pending.insert(path.clone());
                    let kick_path = path.clone();
                    let (cw, ch, fps) = (
                        self.project().canvas.width,
                        self.project().canvas.height,
                        self.project().frame_rate,
                    );
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .spawn(async move {
                                rustcut::render::ffmpeg::compound_cache_render(
                                    &kick_path, cw, ch, fps,
                                );
                            })
                            .await;
                        this.update(cx, |this, cx| {
                            this.filmstrip_pending.remove(&path);
                            cx.notify();
                        })
                        .ok();
                    })
                    .detach();
                }
                continue;
            };
            // never run ffmpeg extraction inside the render pass — read the
            // disk cache only, and kick off background generation for misses
            if let Some((stride, frames)) = filmstrip_frames_cached(&decode_path) {
                let frames = frames
                    .into_iter()
                    .map(|bytes| {
                        let image = Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Jpeg, bytes));
                        image.into()
                    })
                    .collect();
                self.filmstrips.insert(path.clone(), Some((stride, frames)));
                continue;
            }
            if self.filmstrip_pending.contains(&path) {
                continue;
            }
            // cap concurrent ffmpeg decode jobs: at project open every asset
            // otherwise spawns at once and the first preview renders starve
            // — pending slots free up within seconds and the rest follow
            if self.filmstrip_pending.len() >= 2 {
                continue;
            }
            self.filmstrip_pending.insert(path.clone());
            let pending_path = path.clone();
            let decode_for_job = decode_path.clone();
            cx.spawn(async move |this, cx| {
                let path_for_work = decode_for_job.clone();
                let generated = cx
                    .background_executor()
                    .spawn(async move { filmstrip_frames(&path_for_work, 96) })
                    .await;
                this.update(cx, |this, cx| {
                    this.filmstrip_pending.remove(&pending_path);
                    let frames = generated.map(|(stride, frames)| {
                        let frames = frames
                            .into_iter()
                            .map(|bytes| {
                                let image =
                                    Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Jpeg, bytes));
                                image.into()
                            })
                            .collect();
                        (stride, frames)
                    });
                    this.filmstrips.insert(pending_path.clone(), frames);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        for path in missing {
            // waveform extraction decodes the whole audio stream — never
            // inside the render pass; generate on the background executor
            if self.waveform_pending.contains(&path) {
                continue;
            }
            if self.waveform_pending.len() >= 2 {
                continue;
            }
            self.waveform_pending.insert(path.clone());
            let pending_path = path.clone();
            cx.spawn(async move |this, cx| {
                let path_for_work = pending_path.clone();
                let generated = cx
                    .background_executor()
                    .spawn(async move { waveform_png(&path_for_work, 512, 36) })
                    .await;
                this.update(cx, |this, cx| {
                    this.waveform_pending.remove(&pending_path);
                    let source = generated.map(|bytes| {
                        Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes)).into()
                    });
                    this.waveforms.insert(pending_path.clone(), source);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        v_flex()
            .id("studio-root")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &TogglePlay, _, cx| {
                this.toggle_playback(cx);
            }))
            .on_action(cx.listener(|this, _: &SetExportIn, _, cx| {
                this.export_in = Some(this.playhead);
                if let Some(out) = this.export_out && out < this.playhead {
                    this.export_out = None;
                }
                this.status = format!("export in: {:.2}s", this.playhead).into();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SetExportOut, _, cx| {
                if this.export_in.is_some_and(|start| this.playhead <= start) {
                    this.status = "export out must be after export in".into();
                } else {
                    this.export_out = Some(this.playhead);
                    this.status = format!("export out: {:.2}s", this.playhead).into();
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ClearExportRange, _, cx| {
                this.export_in = None;
                this.export_out = None;
                this.status = "export range cleared".into();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShuttleReverse, _, cx| {
                if this.duration() <= 0.0 {
                    this.playing = false;
                    this.status = "timeline is empty — import media before playback".into();
                    cx.notify();
                    return;
                }
                // classic NLE shuttle: repeated presses step up reverse speed
                this.playback_rate = if this.playing && this.playback_rate < 0.0 {
                    (this.playback_rate * 2.0).max(-4.0)
                } else {
                    -1.0
                };
                this.playing = true;
                this.playback_anchor = Some((std::time::Instant::now(), this.playhead));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShuttlePause, _, cx| {
                this.playing = false;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShuttleForward, _, cx| {
                if this.duration() <= 0.0 {
                    this.playing = false;
                    this.status = "timeline is empty — import media before playback".into();
                    cx.notify();
                    return;
                }
                this.playback_rate = if this.playing && this.playback_rate > 0.0 {
                    (this.playback_rate * 2.0).min(4.0)
                } else {
                    1.0
                };
                this.playing = true;
                this.playback_anchor = Some((std::time::Instant::now(), this.playhead));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SplitAtPlayhead, _, cx| {
                this.split_at_playhead(cx);
            }))
            .on_action(cx.listener(|this, _: &SaveProject, _, cx| {
                this.save_project(cx);
            }))
            .on_action(cx.listener(|this, _: &OpenProject, window, cx| {
                this.open_project_dialog(window, cx);
            }))
            .on_action(cx.listener(|this, _: &AddMarkerAtPlayhead, _, cx| {
                this.execute(
                    Command::AddMarker {
                        marker: rustcut::model::Marker {
                            id: format!("mk-{}", uuid_like()),
                            name: "marker".into(),
                            time: this.playhead,
                            color: "#ffcc00".into(),
                        },
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &CopyClip, _, cx| {
                this.copy_selection();
                this.status = "clip copied".into();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DuplicateClip, _, cx| {
                this.duplicate_selected(cx);
            }))
            .on_action(cx.listener(|this, _: &NudgeLeft, _, cx| {
                this.nudge_selected(-1.0 / this.project().frame_rate.max(1.0), cx);
            }))
            .on_action(cx.listener(|this, _: &NudgeRight, _, cx| {
                this.nudge_selected(1.0 / this.project().frame_rate.max(1.0), cx);
            }))
            .on_action(cx.listener(|this, _: &SlipLeft, _, cx| {
                this.slip_selected(-1.0 / this.project().frame_rate.max(1.0), cx);
            }))
            .on_action(cx.listener(|this, _: &SlipRight, _, cx| {
                this.slip_selected(1.0 / this.project().frame_rate.max(1.0), cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleLoop, _, cx| {
                this.loop_playback = !this.loop_playback;
                this.status = if this.loop_playback {
                    "loop playback: on (within in/out points)".into()
                } else {
                    "loop playback: off".into()
                };
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleCompare, _, cx| {
                this.toggle_compare(cx);
            }))
            .on_action(cx.listener(|this, _: &NextMarker, _, cx| {
                this.jump_marker(true, cx);
            }))
            .on_action(cx.listener(|this, _: &PrevMarker, _, cx| {
                this.jump_marker(false, cx);
            }))
            .on_action(cx.listener(|this, _: &JumpStart, _, cx| {
                this.scrub_to(0.0, cx);
            }))
            .on_action(cx.listener(|this, _: &RippleTrimStart, _, cx| {
                this.ripple_trim_to_playhead(true, cx);
            }))
            .on_action(cx.listener(|this, _: &RippleTrimEnd, _, cx| {
                this.ripple_trim_to_playhead(false, cx);
            }))
            .on_action(cx.listener(|this, _: &PrevEditPoint, _, cx| {
                this.jump_to_edit_point(false, cx);
            }))
            .on_action(cx.listener(|this, _: &NextEditPoint, _, cx| {
                this.jump_to_edit_point(true, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSnapping, _, cx| {
                this.snapping_enabled = !this.snapping_enabled;
                this.status = if this.snapping_enabled {
                    "snapping on (n)".into()
                } else {
                    "snapping off (n)".into()
                };
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowKeyboardHelp, _, cx| {
                this.show_help = !this.show_help;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &JumpEnd, _, cx| {
                let end = this
                    .project()
                    .tracks
                    .iter()
                    .flat_map(|t| t.clips.iter())
                    .map(|c| c.timeline_start + c.duration)
                    .fold(0.0_f64, f64::max);
                this.scrub_to(end, cx);
            }))
            .on_action(cx.listener(|this, _: &McCut1, _, cx| {
                this.multicam_cut(1, cx);
            }))
            .on_action(cx.listener(|this, _: &McCut2, _, cx| {
                this.multicam_cut(2, cx);
            }))
            .on_action(cx.listener(|this, _: &McCut3, _, cx| {
                this.multicam_cut(3, cx);
            }))
            .on_action(cx.listener(|this, _: &McCut4, _, cx| {
                this.multicam_cut(4, cx);
            }))
            .on_action(cx.listener(|this, _: &McCut5, _, cx| {
                this.multicam_cut(5, cx);
            }))
            .on_action(cx.listener(|this, _: &McCut6, _, cx| {
                this.multicam_cut(6, cx);
            }))
            .on_action(cx.listener(|this, _: &McCut7, _, cx| {
                this.multicam_cut(7, cx);
            }))
            .on_action(cx.listener(|this, _: &McCut8, _, cx| {
                this.multicam_cut(8, cx);
            }))
            .on_action(cx.listener(|this, _: &McCut9, _, cx| {
                this.multicam_cut(9, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAllClips, _, cx| {
                this.multi_selection = this
                    .project()
                    .tracks
                    .iter()
                    .flat_map(|t| t.clips.iter().map(|c| c.id.clone()))
                    .collect();
                this.selected_clip = this.multi_selection.first().cloned();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &EscapeBack, _, cx| {
                if this.show_settings || this.show_help || this.show_export {
                    this.show_settings = false;
                    this.show_help = false;
                    this.show_export = false;
                } else if this.context_menu.is_some() {
                    this.context_menu = None;
                } else {
                    this.selected_clip = None;
                    this.multi_selection.clear();
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PasteClip, _, cx| {
                this.paste_at_playhead(cx);
            }))
            .on_action(cx.listener(|this, _: &RippleDelete, _, cx| {
                if let Some(clip_id) = this.selected_clip.clone() {
                    this.execute(Command::RippleDeleteClip { clip_id }, cx);
                    this.selected_clip = None;
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &StepBack, _, cx| {
                let step = 1.0 / this.project().frame_rate.max(1.0);
                this.scrub_to(this.playhead - step, cx);
            }))
            .on_action(cx.listener(|this, _: &StepForward, _, cx| {
                let step = 1.0 / this.project().frame_rate.max(1.0);
                this.scrub_to(this.playhead + step, cx);
            }))
            .on_action(cx.listener(|this, _: &UndoEdit, _, cx| {
                if this.engine.undo() {
                    this.status = "undo".into();
                    this.preview_at = -1.0;
                    this.preview_cache.clear();
                        this.render_generation += 1;
                    this.preview_cache_order.clear();
                    this.render_preview_frame(cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &RedoEdit, _, cx| {
                if this.engine.redo() {
                    this.status = "redo".into();
                    this.preview_at = -1.0;
                    this.preview_cache.clear();
                        this.render_generation += 1;
                    this.preview_cache_order.clear();
                    this.render_preview_frame(cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &DeleteClip, _, cx| {
                let targets: Vec<String> = if this.multi_selection.len() > 1 {
                    this.multi_selection.clone()
                } else {
                    this.selected_clip.clone().into_iter().collect()
                };
                // a group delete is a single undo step, like in CapCut
                if targets.len() == 1 {
                    this.execute(
                        Command::RemoveClip {
                            clip_id: targets[0].clone(),
                        },
                        cx,
                    );
                } else if !targets.is_empty() {
                    this.execute(
                        Command::Batch {
                            commands: targets
                                .into_iter()
                                .map(|clip_id| Command::RemoveClip { clip_id })
                                .collect(),
                        },
                        cx,
                    );
                }
                this.selected_clip = None;
                this.multi_selection.clear();
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| {
                this.px_per_second = (this.px_per_second * 1.25).min(640.0);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| {
                this.px_per_second = (this.px_per_second / 1.25).max(10.0);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomFit, _, cx| {
                this.zoom_timeline_to_fit();
                cx.notify();
            }))
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    // root-level press capture for the marquee — direct
                    // handlers inside the scrollable timeline rows never
                    // receive mouse-down hits, but every press bubbles here.
                    // only arm when the press lands inside the rows area
                    if let Some(bounds) = this.timeline_bounds {
                        let within_x = event.position.x >= bounds.origin.x
                            && event.position.x <= bounds.origin.x + bounds.size.width;
                        let within_y = event.position.y >= bounds.origin.y
                            && event.position.y <= bounds.origin.y + bounds.size.height;
                        if within_x && within_y {
                            this.press_pos =
                                Some((event.position.x.into(), event.position.y.into()));
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.finish_marquee_selection(cx);
                }),
            )
            .child(self.title_bar(cx))
            .child(
                h_flex()
                    .flex_1()
                    // row must shrink below its tallest child's content —
                    // a fully populated inspector is far taller than the
                    // window, and without this it stretches the row (and the
                    // preview inside it) past the window bottom
                    .min_h(px(0.0))
                    .w_full()
                    .child(self.media_bin(cx))
                    .child({
                        // the transport row renders inside the timeline
                        // element, so it is part of the timeline's height
                        // budget — not external chrome. counting it outside
                        // (the old math) left the bottom track clipped by
                        // exactly one transport-row height
                        // +8 covers the cumulative 1px borders between the
                        // sections (transport/timeline/status each draw a
                        // top border) — at an exact fit they push the status
                        // bar offscreen
                        let center_h = self.center_content_height();
                        let timeline_h = self.timeline_height();
                        let preview_h = (center_h - timeline_h).max(160.0);
                        v_flex()
                            .flex_1()
                            // let the column shrink below its content width —
                            // without this the widest child (transport row,
                            // preview) pushes the inspector offscreen in
                            // narrow windows
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .h_full()
                            // preview flexes to absorb whatever vertical space
                            // the timeline does not use — fixed heights alone
                            // leave a black void at the bottom whenever the
                            // window is taller than the estimate
                            .child(div().flex_1().min_h(px(preview_h * 0.5)).w_full().child(self.preview_panel(cx)))
                            .child(div().h(px(timeline_h)).w_full().child(self.timeline(cx)))
                    })
                    .child(self.inspector(cx)),
            )
            .child(self.status_bar(cx))
            .child(self.render_context_menu(cx))
            .child(self.render_track_menu(cx))
            .child(self.render_help_overlay(cx))
            .child(self.render_settings_overlay(cx))
            .child(self.render_export_overlay(cx))
    }
}


// parse a css-ish color (named basic colors or #rrggbb) for UI tinting
fn ui_color(color: &str) -> gpui::Rgba {
    let hex = match color {
        "white" => 0xffffff,
        "black" => 0x000000,
        "red" => 0xee4444,
        "yellow" => 0xeedd33,
        "green" => 0x44cc66,
        "blue" => 0x4488ee,
        other => {
            let trimmed = other.trim_start_matches('#');
            u32::from_str_radix(trimmed, 16).unwrap_or(0xffffff)
        }
    };
    gpui::rgb(hex)
}

/// TCP control listener on 127.0.0.1:7899 feeding a command channel.
///
/// Connections are serviced serially, one at a time — a client that
/// connects and never closes (an `nc` without `-q`) blocks every later
/// command, which is why the harness always sends `(echo cmd; sleep 0.4)
/// | nc -q 1`. Loopback-only by construction: this is a testing backdoor,
/// not a remote control surface.
fn spawn_control_listener() -> std::sync::mpsc::Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let listener = match std::net::TcpListener::bind("127.0.0.1:7899") {
            Ok(listener) => listener,
            Err(_) => return,
        };
        for stream in listener.incoming().flatten() {
            use std::io::{BufRead, BufReader};
            let reader = BufReader::new(stream);
            for line in reader.lines() {
                if tx.send(line.unwrap_or_default()).is_err() {
                    return;
                }
            }
        }
    });
    rx
}

fn uuid_simple() -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    COUNTER.fetch_add(1, Ordering::Relaxed) + (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0) % 1_000_000)
}

fn free_slot_on_track(track: &rustcut::model::Track, after: f64, duration: f64) -> f64 {
    let mut start = after.max(0.0);
    for _ in 0..64 {
        let end = start + duration;
        let conflict_end = track
            .clips
            .iter()
            .filter(|c| c.timeline_start < end && c.end() > start)
            .map(|c| c.end())
            .fold(None::<f64>, |acc, e| Some(acc.map_or(e, |a: f64| a.max(e))));
        match conflict_end {
            None => break,
            Some(next) if next > start => start = next,
            Some(_) => break,
        }
    }
    start
}

// Canonical keyframe property keys — must match the renderer
// (transform.x / transform.scale_x / ...), anything else is silently ignored.
fn canonical_keyframe_property(ui_property: &str) -> &'static str {
    match ui_property {
        "scale" => "transform.scale_x",
        "position_x" => "transform.x",
        "position_y" => "transform.y",
        "rotation" => "transform.rotation_degrees",
        // canonical names pass through untouched — critically this includes
        // volume/pan/speed, which the renderer consumes as-is; anything
        // unmapped used to collapse into "opacity" and silently misfile
        // the user's keyframes
        "opacity" => "opacity",
        "volume" => "volume",
        "pan" => "pan",
        "speed" => "speed",
        "transform.x" => "transform.x",
        "transform.y" => "transform.y",
        "transform.scale_x" => "transform.scale_x",
        "transform.scale_y" => "transform.scale_y",
        "transform.rotation_degrees" => "transform.rotation_degrees",
        _ => "opacity",
    }
}

fn snap_time(project: &Project, time: f64, exclude_clip: &str, threshold: f64, playhead: f64) -> f64 {
    let mut best = time;
    let mut best_delta = threshold;
    let mut consider = |candidate: f64, reference: f64| {
        let delta = (candidate - reference).abs();
        if delta < best_delta {
            best_delta = delta;
            best = reference;
        }
    };
    consider(time, playhead);
    consider(time, 0.0);
    for marker in &project.markers {
        consider(time, marker.time);
    }
    for track in &project.tracks {
        for clip in &track.clips {
            if clip.id == exclude_clip {
                continue;
            }
            consider(time, clip.timeline_start);
            consider(time, clip.timeline_start + clip.duration);
        }
    }
    best
}

fn waveform_png(path: &str, width: u32, height: u32) -> Option<Vec<u8>> {
    let peaks = rustcut::media::extract_waveform(path, width as usize).ok()?;
    let mut img = image::RgbaImage::new(width, height);
    let mid = height as f32 / 2.0;
    for (x, peak) in peaks.iter().enumerate() {
        let amplitude = (*peak as f32 * mid).max(1.0);
        let top = (mid - amplitude).max(0.0) as u32;
        let bottom = (mid + amplitude).min(height as f32) as u32;
        for y in top..bottom {
            img.put_pixel(x as u32, y, image::Rgba([86, 218, 128, 128]));
        }
    }
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut png, image::ImageFormat::Png)
        .ok()?;
    Some(png.into_inner())
}

// Filmstrip thumbnails: one jpeg per second of media, cached on disk by
// path+mtime so restarts are instant, sized for the timeline row height.
/// Fast path: read the filmstrip disk cache without ever invoking ffmpeg.
/// Returns None when the cache is absent or incomplete — callers use this
/// inside render passes where blocking extraction is not acceptable.
/// Load a project, transparently recovering a newer autosave backup when
/// one exists (crash recovery — iMovie never loses work).
fn load_project_recovering(
    path: &std::path::Path,
) -> Result<(Project, bool), Box<dyn std::error::Error>> {
    let backup = path.with_extension("autosave.json");
    if backup.exists() {
        let backup_newer = match (std::fs::metadata(&backup), std::fs::metadata(path)) {
            (Ok(b), Ok(p)) => {
                b.modified().ok().zip(p.modified().ok()).map(|(b, p)| b > p).unwrap_or(false)
            }
            _ => false,
        };
        if backup_newer
            && let Ok(project) = Project::load_json(&backup) {
                return Ok((project, true));
            }
    }
    Project::load_json(path).map(|project| (project, false))
}

// resolve what ffmpeg should actually decode for a timeline asset: compound
// clips are nested project json files, so media extraction works on the
// pre-rendered cache mp4. Returns None for compounds whose cache render
// does not exist yet — callers kick off a background render and retry.
fn decode_input_path(asset_path: &str) -> Option<String> {
    if !asset_path.ends_with(".json") {
        return Some(asset_path.to_string());
    }
    let meta = std::fs::metadata(asset_path).ok()?;
    let stamp = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut key = format!("{}-{stamp}-{}", asset_path, meta.len());
    key = key
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    let cached = std::env::temp_dir()
        .join(".rustcut-render-cache")
        .join(format!("compound-preview-{key}.mp4"));
    if cached.exists() {
        Some(cached.to_string_lossy().into_owned())
    } else {
        None
    }
}

fn filmstrip_frames_cached(path: &str) -> Option<(f64, Vec<Vec<u8>>)> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(path).ok()?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    meta.modified().ok().hash(&mut hasher);
    meta.len().hash(&mut hasher);
    let key = format!("{:x}", hasher.finish());
    let dir = std::env::temp_dir().join(format!("rustcut-filmstrip-{key}"));
    if !dir.exists() {
        return None;
    }
    let stride_file = dir.join("stride");
    let stride = std::fs::read_to_string(&stride_file)
        .ok()
        .and_then(|text| text.trim().parse::<f64>().ok())
        .filter(|stride| stride.is_finite() && *stride > 0.0)
        .unwrap_or_else(|| {
            // Caches written before the stride marker existed need one probe
            // migration. New caches avoid spawning ffprobe in the render pass.
            let duration = rustcut::media::probe_media_lenient(std::path::Path::new(path))
                .map(|info| info.duration)
                .unwrap_or(60.0);
            let stride = (duration / 120.0).ceil().max(1.0);
            let _ = std::fs::write(&stride_file, stride.to_string());
            stride
        });
    let mut frames = Vec::new();
    for index in 1..4096 {
        let file = dir.join(format!("f{:04}.jpg", index));
        match std::fs::read(&file) {
            Ok(bytes) => frames.push(bytes),
            Err(_) => break,
        }
    }
    if frames.is_empty() {
        None
    } else {
        Some((stride, frames))
    }
}

fn filmstrip_frames(path: &str, thumb_width: u32) -> Option<(f64, Vec<Vec<u8>>)> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(path).ok()?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    meta.modified().ok().hash(&mut hasher);
    meta.len().hash(&mut hasher);
    let key = format!("{:x}", hasher.finish());
    let dir = std::env::temp_dir().join(format!("rustcut-filmstrip-{key}"));
    // long media would otherwise explode into thousands of frames — stride
    // the extraction so any duration lands near ~120 thumbs
    let duration = rustcut::media::probe_media_lenient(std::path::Path::new(path))
        .map(|info| info.duration)
        .unwrap_or(60.0);
    let stride = (duration / 120.0).ceil().max(1.0);
    let read_frames = |dir: &std::path::Path| {
        let mut frames = Vec::new();
        for index in 1..4096 {
            let file = dir.join(format!("f{:04}.jpg", index));
            match std::fs::read(&file) {
                Ok(bytes) => frames.push(bytes),
                Err(_) => break,
            }
        }
        frames
    };
    if let Some(cached) = filmstrip_frames_cached(path) {
        return Some(cached);
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).ok()?;
    let _ = std::fs::write(dir.join("stride"), stride.to_string());
    let filter = format!("fps=1/{},scale={}:-2", stride as u32, thumb_width);
    let output_pattern = dir.join("f%04d.jpg").to_string_lossy().into_owned();
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner", "-loglevel", "error", "-y", "-i", path,
            "-vf", &filter,
            "-q:v", "5", "-start_number", "1",
            &output_pattern,
        ])
        .output()
        .ok()?;
    if !status.status.success() {
        return None;
    }
    let frames = read_frames(&dir);
    if frames.is_empty() { None } else { Some((stride, frames)) }
}

fn uuid_like() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!("{:x}{:x}", nanos, std::process::id())
}

fn clip_track(studio: &Studio, clip_id: &str) -> String {
    studio
        .project()
        .find_clip(clip_id)
        .map(|(track, _)| track.id.clone())
        .unwrap_or_default()
}

fn format_timecode(seconds: f64, frame_rate: f64) -> String {
    let total = seconds.max(0.0);
    let hours = (total / 3600.0).floor() as u32;
    let minutes = ((total % 3600.0) / 60.0).floor() as u32;
    let secs = (total % 60.0).floor() as u32;
    let frames = (total.fract() * frame_rate).floor() as u32;
    format!("{hours:02}:{minutes:02}:{secs:02}:{frames:02}")
}

// zero-copy frame path: build a gpui RenderImage directly in its native
// BGRA layout instead of encoding PNG and letting gpui decode it back —
// the roundtrip cost 15-50ms per preview frame for zero benefit

/// Effects-free clone of the project for the before/after compare view:
/// every clip effect cleared and adjustment tracks removed, so the left
/// half of the preview shows the untreated picture.
fn stripped_compare_project(project: &rustcut::model::Project) -> rustcut::model::Project {
    let mut stripped = project.clone();
    stripped
        .tracks
        .retain(|track| track.kind != rustcut::model::TrackKind::Adjustment);
    for track in stripped.tracks.iter_mut() {
        for clip in track.clips.iter_mut() {
            clip.effects.clear();
        }
    }
    stripped
}

/// Split-screen merge of two same-sized frames: left half from `before`,
/// right half from `after`, with a one-pixel white divider baked in.
fn merge_compare_ppm(before: &[u8], after: &[u8]) -> Option<Vec<u8>> {
    let (bw, bh, brgb) = parse_ppm_rgb(before)?;
    let (aw, ah, argb) = parse_ppm_rgb(after)?;
    if bw != aw || bh != ah {
        return None;
    }
    let width = bw as usize;
    let height = bh as usize;
    let mut merged = vec![0u8; width * height * 3];
    let mid = width / 2;
    for y in 0..height {
        for x in 0..width {
            let index = (y * width + x) * 3;
            if x == mid {
                merged[index] = 255;
                merged[index + 1] = 255;
                merged[index + 2] = 255;
            } else if x < mid {
                merged[index..index + 3].copy_from_slice(&brgb[index..index + 3]);
            } else {
                merged[index..index + 3].copy_from_slice(&argb[index..index + 3]);
            }
        }
    }
    let header = format!("P6\n{} {}\n255\n", bw, bh);
    let mut ppm = header.into_bytes();
    ppm.extend_from_slice(&merged);
    Some(ppm)
}


// rasterize one keyframe track into a small RGBA bitmap for the inspector:
// dark panel background, horizontal zero/value-extent gridlines, the easing-
// aware curve, and a dot per keyframe point. returns premultiplied rgba

// bounds of inspector keyframe-curve strips, captured during prepaint so
// click positions can be converted into curve-local fractions
struct StudioBoundsStore(std::collections::HashMap<String, Bounds<Pixels>>);

impl gpui::Global for StudioBoundsStore {}

fn ensure_studio_bounds_store(cx: &mut App) {
    if cx.try_global::<StudioBoundsStore>().is_none() {
        cx.set_global(StudioBoundsStore(std::collections::HashMap::new()));
    }
}


fn click_fallback_value(track: &rustcut::model::KeyframeTrack) -> f64 {
    track.points.first().map(|p| p.value).unwrap_or(0.0)
}

/// Paints one property's envelope into the curve editor strip: easing-
/// aware polyline sampling (bezier segments integrate the control-point
/// velocities rather than linearly interpolating), keyframe dots sized
/// for grabbing, and the playhead marker. The mapping from curve space
/// to screen space is frozen at gesture start during drags — otherwise
/// the act of moving a keyframe would rescale the curve underneath the
/// pointer and the drag would jitter against itself.
fn rasterize_keyframe_curve(
    points: &[rustcut::model::Keyframe],
    duration: f64,
    width: u32,
    height: u32,
    playhead_local: f64,
) -> Option<Vec<u8>> {
    if points.is_empty() || duration <= 0.0 || width < 8 || height < 8 {
        return None;
    }
    let (w, h) = (width as usize, height as usize);
    let mut buf = vec![0u8; w * h * 4];
    let set_px = |buf: &mut [u8], x: usize, y: usize, r: u8, g: u8, b: u8, a: u8| {
        if x < w && y < h {
            let i = (y * w + x) * 4;
            buf[i] = r;
            buf[i + 1] = g;
            buf[i + 2] = b;
            buf[i + 3] = a;
        }
    };
    // panel background — opaque dark so the bitmap is visible even empty
    for y in 0..h {
        for x in 0..w {
            set_px(&mut buf, x, y, 4, 6, 5, 255);
        }
    }
    let (mut vmin, mut vmax) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in points {
        vmin = vmin.min(p.value);
        vmax = vmax.max(p.value);
    }
    if (vmax - vmin).abs() < 1e-9 {
        vmin -= 0.5;
        vmax += 0.5;
    }
    let pad = (vmax - vmin) * 0.12;
    vmin -= pad;
    vmax += pad;
    let tmax = points.last().map(|p| p.time).unwrap_or(duration).max(duration).max(0.001);
    let x_of = |t: f64| ((t / tmax) * (w - 1) as f64).round() as usize;
    let y_of = |v: f64| {
        let f = 1.0 - (v - vmin) / (vmax - vmin);
        (f * (h - 1) as f64).round() as usize
    };
    // gridlines at quarter values
    for frac in [0.25, 0.5, 0.75] {
        let y = ((1.0 - frac) * (h - 1) as f64) as usize;
        for x in 0..w {
            if x % 4 < 2 {
                set_px(&mut buf, x, y, 32, 38, 34, 255);
            }
        }
    }
    // curve — sample through the real easing evaluator
    let mut prev: Option<(usize, usize)> = None;
    for x in 0..w {
        let t = (x as f64 / (w - 1) as f64) * tmax;
        if let Some(v) = rustcut::animation::sample_keyframes(points, t) {
            let y = y_of(v);
            if let Some((px0, py0)) = prev {
                // connect with a vertical-ish line for steep segments
                let (mut lo, mut hi) = (py0.min(y), py0.max(y));
                if x != px0 {
                    lo = lo.min(h - 1);
                    hi = hi.min(h - 1);
                }
                for yy in lo..=hi {
                    set_px(&mut buf, x, yy, 86, 218, 128, 255);
                }
            }
            set_px(&mut buf, x, y, 86, 218, 128, 255);
            prev = Some((x, y));
        }
    }
    // bezier control handles: the right point's controls govern each
    // segment — draw tangent lines from both endpoints plus draggable
    // handle dots, mirroring how CapCut/Resolve expose curve editing
    let line = |buf: &mut [u8], x0: usize, y0: usize, x1: usize, y1: usize, r: u8, g: u8, b: u8| {
        let steps = (x1 as i32 - x0 as i32).abs().max((y1 as i32 - y0 as i32).abs()).max(1) as usize;
        for step in 0..=steps {
            let frac = step as f64 / steps as f64;
            let lx = (x0 as f64 + (x1 as f64 - x0 as f64) * frac).round() as usize;
            let ly = (y0 as f64 + (y1 as f64 - y0 as f64) * frac).round() as usize;
            if lx < w && ly < h {
                set_px(buf, lx, ly, r, g, b, 255);
            }
        }
    };
    for pair in points.windows(2) {
        let (left, right) = (&pair[0], &pair[1]);
        if right.easing != rustcut::model::Easing::Bezier {
            continue;
        }
        let controls = right.bezier.unwrap_or([0.42, 0.0, 0.58, 1.0]);
        let span_t = (right.time - left.time).max(1e-9);
        let span_v = right.value - left.value;
        if span_v.abs() < 1e-9 {
            continue;
        }
        let h1x = x_of(left.time + controls[0].clamp(0.0, 1.0) * span_t);
        let h1y = y_of(left.value + controls[1] * span_v);
        let h2x = x_of(left.time + controls[2].clamp(0.0, 1.0) * span_t);
        let h2y = y_of(left.value + controls[3] * span_v);
        let (lx, ly) = (x_of(left.time), y_of(left.value));
        let (rx, ry) = (x_of(right.time), y_of(right.value));
        line(&mut buf, lx, ly, h1x, h1y, 150, 150, 160);
        line(&mut buf, rx, ry, h2x, h2y, 150, 150, 160);
        for (hx, hy) in [(h1x, h1y), (h2x, h2y)] {
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    set_px(
                        &mut buf,
                        (hx as i32 + dx).max(0) as usize,
                        (hy as i32 + dy).max(0) as usize,
                        190,
                        190,
                        190,
                        255,
                    );
                }
            }
        }
    }
    // keyframe dots
    for p in points {
        let cx = x_of(p.time);
        let cy = y_of(p.value);
        for dy in -1i32..=1 {
            for dx in -1i32..=1 {
                set_px(
                    &mut buf,
                    (cx as i32 + dx).max(0) as usize,
                    (cy as i32 + dy).max(0) as usize,
                    255,
                    255,
                    255,
                    255,
                );
            }
        }
    }
    // playhead position — vertical accent line when inside the strip range
    if playhead_local >= 0.0 && playhead_local <= tmax {
        let px0 = x_of(playhead_local);
        for y in 0..h {
            set_px(&mut buf, px0, y, 86, 218, 128, 170);
        }
    }
    Some(buf)
}

fn rgba_to_render_image(width: u32, height: u32, rgba: &[u8]) -> Option<std::sync::Arc<gpui::RenderImage>> {
    let mut data = image::RgbaImage::from_raw(width, height, rgba.to_vec())?;
    // gpui frames are BGRA — swap the channels once here rather than asking
    // ffmpeg for bgra so the stream stays consumer-neutral
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(std::sync::Arc::new(gpui::RenderImage::new(
        smallvec::SmallVec::from_elem(image::Frame::new(data), 1),
    )))
}


fn ppm_to_render_image(ppm: &[u8]) -> Option<std::sync::Arc<gpui::RenderImage>> {
    let (width, height, rgba) = parse_ppm_rgba(ppm)?;
    let mut data = image::RgbaImage::from_raw(width, height, rgba)?;
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(std::sync::Arc::new(gpui::RenderImage::new(
        smallvec::SmallVec::from_elem(image::Frame::new(data), 1),
    )))
}


fn parse_ppm_rgb(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut parts = bytes.splitn(4, |byte| byte.is_ascii_whitespace());
    if parts.next()? != b"P6" {
        return None;
    }
    let width = std::str::from_utf8(parts.next()?).ok()?.parse::<u32>().ok()?;
    let height = std::str::from_utf8(parts.next()?).ok()?.parse::<u32>().ok()?;
    let rest = parts.next()?;
    if rest.len() < 4 || !rest.starts_with(b"255") {
        return None;
    }
    Some((width, height, rest[4..].to_vec()))
}

fn parse_ppm_rgba(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut parts = bytes.splitn(4, |byte| byte.is_ascii_whitespace());
    if parts.next()? != b"P6" {
        return None;
    }
    let width = std::str::from_utf8(parts.next()?).ok()?.parse::<u32>().ok()?;
    let height = std::str::from_utf8(parts.next()?).ok()?.parse::<u32>().ok()?;
    let rest = parts.next()?;
    if rest.len() < 4 || !rest.starts_with(b"255") {
        return None;
    }
    let rgb = &rest[4..];
    let pixels = (width * height) as usize;
    if rgb.len() < pixels * 3 {
        return None;
    }
    let mut rgba = Vec::with_capacity(pixels * 4);
    for px in rgb[..pixels * 3].as_chunks::<3>().0 {
        // the bytes feed a PNG encoder (image::RgbaImage), which expects
        // RGBA — a BGRA swap here silently inverted red and blue in every
        // preview frame while white/gray text and symmetric content looked
        // fine, hiding the bug
        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    Some((width, height, rgba))
}

fn initial_playhead(project: &Project) -> f64 {
    // A saved cover frame is the project's representative frame. Starting
    // there keeps demo and recovered projects visually meaningful while a
    // blank project still starts at zero.
    project
        .cover_time
        .unwrap_or(0.0)
        .clamp(0.0, project.duration())
}

fn blank_project() -> Project {
    // Startup and File → New use the same editable skeleton: empty projects
    // still show the video/audio lanes the first imported clip will use.
    let mut project = Project::new("untitled", "Untitled project", 1920, 1080, 30.0);
    project.tracks.push(rustcut::model::Track {
        id: "track-v1".into(),
        name: "video 1".into(),
        kind: rustcut::model::TrackKind::Video,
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
    project.tracks.push(rustcut::model::Track {
        id: "track-a1".into(),
        name: "audio 1".into(),
        kind: rustcut::model::TrackKind::Audio,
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
    project
}

fn demo_project() -> Project {
    blank_project()
}
