//! rustcut-cli — command-line entry point.
//!
//! Headless access to the editor core: validate and inspect project
//! files, run exports, and drive the verification harness without a UI.
//! Interactive editing lives in the studio binary; this binary exists
//! for scripting, CI and batch rendering.

use rustcut::audio::{export_audio_mix, render_audio_mix};
use rustcut::commands::{Command as EditCommand, CommandEngine};
use rustcut::edl::write_edl;
use rustcut::fcpxml::{read_fcpxml, write_fcpxml};
use rustcut::gpu::render_project_gpu_preview;
use rustcut::media::{extract_waveform, probe_media_lenient};
use rustcut::model::{
    AssetRef, AssetType, Clip, Crop, Effect, EffectKind, KeyframeTrack, Project, Track, TrackKind,
    Transform,
};
use rustcut::otio::{read_otio, write_otio};
use rustcut::render::{
    export_project_gpu_with_config, export_project_with_config, render_preview_ppm, ExportConfig,
};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("validate") => {
            let path = args.next().ok_or("usage: rustcut validate PROJECT.json")?;
            let project = Project::load_json(path)?;
            // Validation checks whether Studio can continue editing the file;
            // export paths still apply strict non-empty-timeline validation.
            project.validate_for_edit()?;
            println!(
                "valid project: {} clips, {:.3}s",
                clip_count(&project),
                project.duration()
            );
        }
        Some("inspect") => {
            let path = args.next().ok_or("usage: rustcut inspect MEDIA")?;
            let info = probe_media_lenient(path)?;
            println!("{}", serde_json::to_string_pretty(&info)?);
        }
        Some("waveform") => {
            let path = args
                .next()
                .ok_or("usage: rustcut waveform MEDIA [BUCKETS]")?;
            let buckets = args
                .next()
                .and_then(|value| value.parse::<usize>().ok())
                .unwrap_or(256);
            let peaks = extract_waveform(path, buckets)?;
            println!("{}", serde_json::to_string(&peaks)?);
        }
        Some("audio") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut audio PROJECT.json [CACHE_DIR]")?;
            let cache_dir = args.next().unwrap_or_else(|| "out/.cache".into());
            let project = Project::load_json(project_path)?;
            let output = render_audio_mix(&project, cache_dir)?;
            println!("audio mix: {}", output.display());
        }
        Some("audio-export") => {
            let project_path = args.next().ok_or(
                "usage: rustcut audio-export PROJECT.json OUTPUT.(wav|mp3|m4a)",
            )?;
            let output = args.next().ok_or(
                "usage: rustcut audio-export PROJECT.json OUTPUT.(wav|mp3|m4a)",
            )?;
            let project = Project::load_json(project_path)?;
            let extension = std::path::Path::new(&output)
                .extension()
                .and_then(|extension| extension.to_str())
                .map(|extension| extension.to_ascii_lowercase())
                .unwrap_or_default();
            let (codec, bitrate) = match extension.as_str() {
                "mp3" => ("libmp3lame", "192k"),
                "wav" => ("pcm_s16le", "0"),
                _ => ("aac", "160k"),
            };
            let output = export_audio_mix(&project, &output, codec, bitrate)?;
            println!("audio exported: {}", output.display());
        }
        Some("import") => {
            let media_path = args
                .next()
                .ok_or("usage: rustcut import MEDIA PROJECT.json [NAME]")?;
            let project_path = args
                .next()
                .ok_or("usage: rustcut import MEDIA PROJECT.json [NAME]")?;
            let name = args.next().unwrap_or_else(|| "Imported project".into());
            let project = import_project(Path::new(&media_path), &name)?;
            project.save_json(&project_path)?;
            println!(
                "imported {} clips into {} ({:.3}s)",
                clip_count(&project),
                project_path,
                project.duration()
            );
        }
        Some("edit") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut edit PROJECT.json OPERATION [ARGS] [--out OUTPUT.json]")?;
            let operation_args: Vec<String> = args.by_ref().collect();
            let mut plain = Vec::new();
            let mut explicit_output = None;
            let mut index = 0;
            while index < operation_args.len() {
                if operation_args[index] == "--out" {
                    explicit_output = operation_args.get(index + 1).cloned();
                    index += 2;
                } else {
                    plain.push(operation_args[index].clone());
                    index += 1;
                }
            }
            let project = Project::load_json(&project_path)?;
            let mut engine = CommandEngine::new(project);
            if plain.first().map(String::as_str) == Some("cut-silence") {
                let clip_id = plain
                    .get(1)
                    .ok_or("usage: rustcut edit PROJECT.json cut-silence CLIP_ID [THRESHOLD_DB] [MIN_DURATION]")?
                    .clone();
                let threshold = plain
                    .get(2)
                    .and_then(|value| value.parse::<f64>().ok())
                    .unwrap_or(-40.0);
                let minimum = plain
                    .get(3)
                    .and_then(|value| value.parse::<f64>().ok())
                    .unwrap_or(0.5)
                    .max(0.05);
                let (track_id, clip) = engine
                    .project()
                    .tracks
                    .iter()
                    .flat_map(|track| track.clips.iter().map(move |clip| (track.id.clone(), clip)))
                    .find(|(_, clip)| clip.id == clip_id)
                    .map(|(track_id, clip)| (track_id, clip.clone()))
                    .ok_or_else(|| format!("clip not found: {clip_id}"))?;
                if clip.reverse || clip.keyframes.iter().any(|track| track.property == "speed") {
                    return Err("cut-silence requires forward constant-speed media".into());
                }
                let source_duration = clip.source_out() - clip.source_in;
                if source_duration <= 0.2 {
                    return Err("clip is too short for silence cutting".into());
                }
                let silences = rustcut::media::detect_silence_intervals(
                    &clip.asset.path,
                    clip.source_in,
                    clip.source_out(),
                    threshold,
                    minimum,
                )
                .map_err(|error| format!("silence detection failed: {error}"))?;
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
                    return Err("the whole clip is silent".into());
                }
                let mut commands = vec![EditCommand::RemoveClip {
                    clip_id: clip_id.clone(),
                }];
                let mut timeline_cursor = clip.timeline_start;
                for (index, (start, end)) in audible.iter().enumerate() {
                    let mut segment = clip.clone();
                    segment.id = rustcut::commands::unique_clip_id(
                        engine.project(),
                        &format!("silence-cut-{index}"),
                    );
                    segment.name = format!("{} · {}", clip.name, index + 1);
                    segment.timeline_start = timeline_cursor;
                    segment.duration = (end - start) / speed;
                    segment.source_in = clip.source_in + start;
                    segment.keyframes = rustcut::animation::slice_constant_speed_keyframes(
                        &clip.keyframes,
                        *start,
                        *end,
                        speed,
                    );
                    segment.transition_out = None;
                    timeline_cursor += segment.duration;
                    commands.push(EditCommand::AddClip {
                        track_id: track_id.clone(),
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
                    commands.push(EditCommand::RippleShiftAfter {
                        at: clip.end(),
                        delta: -removed_duration,
                    });
                }
                engine.execute(EditCommand::Batch { commands })?;
                println!(
                    "cut silence into {} audible segments, rippled {removed_duration:.2}s",
                    audible.len()
                );
            } else if plain.first().map(String::as_str) == Some("split-scenes") {
                // Macro operation: detect scene cuts in the clip's media and
                // split at each one, right to left so earlier positions stay
                // valid. Undo history records one entry per cut.
                let clip_id = plain
                    .get(1)
                    .ok_or("usage: rustcut edit PROJECT.json split-scenes CLIP_ID [THRESHOLD]")?
                    .clone();
                let threshold = plain
                    .get(2)
                    .and_then(|value| value.parse::<f64>().ok())
                    .unwrap_or(0.28);
                let clip = engine
                    .project()
                    .tracks
                    .iter()
                    .flat_map(|track| track.clips.iter())
                    .find(|clip| clip.id == clip_id)
                    .ok_or_else(|| format!("clip not found: {clip_id}"))?
                    .clone();
                let source_times =
                    rustcut::media::detect_scene_changes(&clip.asset.path, threshold)
                        .map_err(|error| format!("scene detection failed: {error}"))?;
                let mut cuts: Vec<f64> = source_times
                    .iter()
                    .filter_map(|source_time| {
                        let elapsed = if clip.reverse {
                            clip.source_out() - source_time
                        } else {
                            source_time - clip.source_in
                        };
                        let timeline = clip.timeline_start + elapsed / clip.speed.max(0.000_001);
                        (timeline > clip.timeline_start + 0.05 && timeline < clip.end() - 0.05)
                            .then_some(timeline)
                    })
                    .collect();
                cuts.sort_by(f64::total_cmp);
                cuts.dedup();
                if cuts.is_empty() {
                    println!("no scene cuts detected in {clip_id}");
                }
                let mut working_id = clip_id.clone();
                for (index, cut) in cuts.iter().enumerate() {
                    engine.execute(EditCommand::SplitClip {
                        left_id: format!("{clip_id}-scene{index}"),
                        right_id: format!("{clip_id}-rest{index}"),
                        clip_id: working_id.clone(),
                        at: *cut,
                    })?;
                    working_id = format!("{clip_id}-rest{index}");
                }
                if !cuts.is_empty() {
                    println!("split {clip_id} at {} scene cuts", cuts.len());
                }
            } else {
                let command = parse_edit_operation(&plain, engine.project())?;
                engine.execute(command)?;
            }
            let destination = explicit_output.unwrap_or(project_path);
            engine.project().save_json(&destination)?;
            println!("edited project: {destination}");
        }
        Some("preview") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut preview PROJECT.json TIME OUTPUT.ppm")?;
            let time = args
                .next()
                .and_then(|value| value.parse::<f64>().ok())
                .ok_or("usage: rustcut preview PROJECT.json TIME OUTPUT.ppm")?;
            let output = args
                .next()
                .ok_or("usage: rustcut preview PROJECT.json TIME OUTPUT.ppm")?;
            let project = Project::load_json(project_path)?;
            let ppm = render_preview_ppm(&project, time, &ExportConfig::default())?;
            std::fs::write(&output, ppm)?;
            println!("preview: {output}");
        }
        Some("bundle") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut bundle PROJECT.json OUTPUT.tar.gz")?;
            let output = args
                .next()
                .ok_or("usage: rustcut bundle PROJECT.json OUTPUT.tar.gz")?;
            bundle_project(Path::new(&project_path), Path::new(&output))?;
            println!("bundled project: {output}");
        }
        Some("unbundle") => {
            let bundle_path = args
                .next()
                .ok_or("usage: rustcut unbundle BUNDLE.tar.gz DIRECTORY")?;
            let directory = args
                .next()
                .ok_or("usage: rustcut unbundle BUNDLE.tar.gz DIRECTORY")?;
            let project = unbundle_project(Path::new(&bundle_path), Path::new(&directory))?;
            println!("unbundled project: {}", project.display());
        }
        Some("gpu-export") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut gpu-export PROJECT.json OUTPUT.mp4 [START END]")?;
            let output = args
                .next()
                .ok_or("usage: rustcut gpu-export PROJECT.json OUTPUT.mp4 [START END]")?;
            let config = ExportConfig {
                export_start: args.next().and_then(|value| value.parse::<f64>().ok()),
                export_end: args.next().and_then(|value| value.parse::<f64>().ok()),
                ..ExportConfig::default()
            };
            let project = Project::load_json(project_path)?;
            let report = export_project_gpu_with_config(&project, &output, &config)?;
            println!(
                "gpu exported {} ({} clips, {:.3}s)",
                report.output.display(),
                report.rendered_clips,
                report.duration_seconds
            );
        }
        Some("gpu-snapshot") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut gpu-snapshot PROJECT.json TIME OUTPUT.png")?;
            let time = args
                .next()
                .ok_or("usage: rustcut gpu-snapshot PROJECT.json TIME OUTPUT.png")?
                .parse::<f64>()?;
            let output = args
                .next()
                .ok_or("usage: rustcut gpu-snapshot PROJECT.json TIME OUTPUT.png")?;
            let project = Project::load_json(project_path)?;
            let frame = render_project_gpu_preview(&project, time, 1.0)?;
            write_rgba_png(&frame.rgba, frame.width, frame.height, Path::new(&output))?;
            println!("gpu snapshot exported: {output}");
        }
        Some("captions-export") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut captions-export PROJECT.json OUTPUT.(srt|vtt|ass)")?;
            let output = args
                .next()
                .ok_or("usage: rustcut captions-export PROJECT.json OUTPUT.(srt|vtt|ass)")?;
            let project = Project::load_json(&project_path)?;
            let mut captions: Vec<rustcut::captions::Caption> = project
                .tracks
                .iter()
                .filter(|track| track.kind == rustcut::model::TrackKind::Text)
                .flat_map(|track| track.clips.iter())
                .filter_map(|clip| {
                    clip.text_content
                        .as_ref()
                        .map(|text| rustcut::captions::Caption {
                            start: clip.timeline_start,
                            end: clip.end(),
                            text: text.clone(),
                        })
                })
                .collect();
            captions.sort_by(|left, right| left.start.total_cmp(&right.start));
            if captions.is_empty() {
                return Err("no text captions to export".into());
            }
            let contents = if output.ends_with(".vtt") {
                rustcut::captions::write_vtt(&captions)
            } else if output.ends_with(".ass") || output.ends_with(".ssa") {
                rustcut::captions::write_ass(&captions)
            } else {
                rustcut::captions::write_srt(&captions)
            };
            std::fs::write(&output, contents)?;
            println!("exported {} captions: {output}", captions.len());
        }
        Some("captions-import") => {
            let input = args
                .next()
                .ok_or("usage: rustcut captions-import INPUT.(srt|vtt|ass) PROJECT.json")?;
            let project_path = args
                .next()
                .ok_or("usage: rustcut captions-import INPUT.(srt|vtt|ass) PROJECT.json")?;
            let contents = std::fs::read_to_string(&input)?;
            let captions = if input.ends_with(".vtt") {
                rustcut::captions::parse_vtt(&contents)
            } else if input.ends_with(".ass") || input.ends_with(".ssa") {
                rustcut::captions::parse_ass(&contents)
            } else {
                rustcut::captions::parse_srt(&contents)
            };
            if captions.is_empty() {
                return Err("no captions found in input".into());
            }
            let mut captions = captions;
            rustcut::captions::normalize_overlaps(&mut captions);
            if captions.is_empty() {
                return Err("captions are empty after overlap normalization".into());
            }
            let mut project = Project::load_json(&project_path)?;
            let mut track_number = project.tracks.len() + 1;
            let mut track_id = format!("caption-track-{track_number}");
            while project.tracks.iter().any(|track| track.id == track_id) {
                track_number += 1;
                track_id = format!("caption-track-{track_number}");
            }
            project.tracks.push(rustcut::model::Track {
                id: track_id.clone(),
                name: format!("Captions {track_number}"),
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
            });
            let count = captions.len();
            for (index, caption) in captions.iter().enumerate() {
                let clip = rustcut::model::Clip {
                    id: rustcut::commands::unique_clip_id(&project, &format!("caption-{index}")),
                    name: format!("Caption {}", index + 1),
                    enabled: true,
                    color: Some("yellow".into()),
                    asset: rustcut::model::AssetRef {
                        path: String::new(),
                        proxy_path: None,
                        media_type: rustcut::model::AssetType::Text,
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
                    crop: Default::default(),
                    mask: None,
                    transition_out: None,
                    blend_mode: rustcut::model::BlendMode::Normal,
                    transform: rustcut::model::Transform {
                        y: 145.0,
                        ..Default::default()
                    },
                    opacity: 1.0,
                    volume: 0.0,
                    pan: 0.0,
                    effects: Vec::new(),
                    keyframes: Vec::new(),
                    group_id: None,
                };
                if let Some(track) = project.tracks.iter_mut().find(|track| track.id == track_id) {
                    track.clips.push(clip);
                }
            }
            project.validate()?;
            project.save_json(&project_path)?;
            println!("imported {count} captions into {project_path}");
        }
        Some("loudness") => {
            let media = args.next().ok_or("usage: rustcut loudness MEDIA")?;
            let lufs = rustcut::media::measure_integrated_loudness(&media)
                .map_err(|error| format!("loudness measurement failed: {error}"))?;
            println!("integrated loudness: {lufs:.1} LUFS");
        }
        Some("silences") => {
            let media = args
                .next()
                .ok_or("usage: rustcut silences MEDIA [THRESHOLD_DB] [MIN_DURATION]")?;
            let threshold = args
                .next()
                .and_then(|value| value.parse::<f64>().ok())
                .unwrap_or(-40.0);
            let minimum = args
                .next()
                .and_then(|value| value.parse::<f64>().ok())
                .unwrap_or(0.5);
            let duration = rustcut::media::probe_media_lenient(&media)
                .map(|info| info.duration)
                .unwrap_or(0.0);
            let intervals =
                rustcut::media::detect_silence_intervals(&media, 0.0, duration, threshold, minimum)
                    .map_err(|error| format!("silence detection failed: {error}"))?;
            println!("{} silent intervals:", intervals.len());
            for (start, end) in &intervals {
                println!("  {start:.3}..{end:.3}");
            }
        }
        Some("beats") => {
            let media = args.next().ok_or("usage: rustcut beats MEDIA")?;
            let times = rustcut::media::detect_beat_times(&media)
                .map_err(|error| format!("beat detection failed: {error}"))?;
            println!("{} beats:", times.len());
            for time in &times {
                println!("  {time:.3}");
            }
        }
        Some("scenes") => {
            let media = args
                .next()
                .ok_or("usage: rustcut scenes MEDIA [THRESHOLD]")?;
            let threshold = args
                .next()
                .and_then(|value| value.parse::<f64>().ok())
                .unwrap_or(0.28);
            let times = rustcut::media::detect_scene_changes(&media, threshold)
                .map_err(|error| format!("scene detection failed: {error}"))?;
            println!("{} scene cuts:", times.len());
            for time in &times {
                println!("  {time:.3}");
            }
        }
        Some("cover-set") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut cover-set PROJECT.json TIME")?;
            let time = args
                .next()
                .ok_or("usage: rustcut cover-set PROJECT.json TIME")?
                .parse::<f64>()?;
            let mut project = Project::load_json(&project_path)?;
            if !time.is_finite() || time < 0.0 {
                return Err("cover time must be finite and non-negative".into());
            }
            project.cover_time = (time > 0.0).then_some(time);
            project.save_json(&project_path)?;
            println!("cover set to {time:.3}s: {project_path}");
        }
        Some("cover-export") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut cover-export PROJECT.json OUTPUT.png")?;
            let output = args
                .next()
                .ok_or("usage: rustcut cover-export PROJECT.json OUTPUT.png")?;
            let project = Project::load_json(&project_path)?;
            let time = project.cover_time.unwrap_or(0.0);
            write_snapshot(&project, time, std::path::Path::new(&output))?;
            println!("cover exported: {output}");
        }
        Some("fcpxml-import") => {
            let input = args
                .next()
                .ok_or("usage: rustcut fcpxml-import INPUT.fcpxml PROJECT.json")?;
            let project_path = args
                .next()
                .ok_or("usage: rustcut fcpxml-import INPUT.fcpxml PROJECT.json")?;
            let xml = std::fs::read_to_string(input)?;
            let project = read_fcpxml(&xml)?;
            project.save_json(&project_path)?;
            println!("fcpxml imported: {project_path}");
        }
        Some("fcpxml-export") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut fcpxml-export PROJECT.json OUTPUT.fcpxml")?;
            let output = args
                .next()
                .ok_or("usage: rustcut fcpxml-export PROJECT.json OUTPUT.fcpxml")?;
            let project = Project::load_json(project_path)?;
            std::fs::write(&output, write_fcpxml(&project))?;
            println!("fcpxml exported: {output}");
        }
        Some("otio-import") => {
            let input = args
                .next()
                .ok_or("usage: rustcut otio-import INPUT.otio PROJECT.json")?;
            let project_path = args
                .next()
                .ok_or("usage: rustcut otio-import INPUT.otio PROJECT.json")?;
            let json = std::fs::read_to_string(input)?;
            let project = read_otio(&json).map_err(std::io::Error::other)?;
            project.save_json(&project_path)?;
            println!("otio imported: {project_path}");
        }
        Some("otio-export") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut otio-export PROJECT.json OUTPUT.otio")?;
            let output = args
                .next()
                .ok_or("usage: rustcut otio-export PROJECT.json OUTPUT.otio")?;
            let project = Project::load_json(project_path)?;
            std::fs::write(&output, write_otio(&project)?)?;
            println!("otio exported: {output}");
        }
        Some("edl-export") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut edl-export PROJECT.json OUTPUT.edl")?;
            let output = args
                .next()
                .ok_or("usage: rustcut edl-export PROJECT.json OUTPUT.edl")?;
            let project = Project::load_json(project_path)?;
            std::fs::write(&output, write_edl(&project))?;
            println!("edl exported: {output}");
        }
        Some("markers-export") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut markers-export PROJECT.json OUTPUT.(txt|csv)")?;
            let output = args
                .next()
                .ok_or("usage: rustcut markers-export PROJECT.json OUTPUT.(txt|csv)")?;
            export_markers(Path::new(&project_path), Path::new(&output))?;
            println!("exported markers: {output}");
        }
        Some("markers-import") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut markers-import PROJECT.json INPUT.(txt|csv) [--out OUTPUT.json]")?;
            let input = args
                .next()
                .ok_or("usage: rustcut markers-import PROJECT.json INPUT.(txt|csv) [--out OUTPUT.json]")?;
            let mut output = None;
            while let Some(value) = args.next() {
                match value.as_str() {
                    "--out" => {
                        output = Some(args.next().ok_or(
                            "usage: rustcut markers-import PROJECT.json INPUT.(txt|csv) [--out OUTPUT.json]",
                        )?);
                    }
                    _ if output.is_none() => output = Some(value),
                    _ => return Err(format!("unknown markers-import argument: {value}").into()),
                }
            }
            let output = output.unwrap_or_else(|| project_path.clone());
            let count = import_markers(
                Path::new(&project_path),
                Path::new(&input),
                Path::new(&output),
            )?;
            println!("imported {count} markers into {output}");
        }
        Some("snapshot") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut snapshot PROJECT.json TIME OUTPUT.png")?;
            let time = args
                .next()
                .and_then(|value| value.parse::<f64>().ok())
                .ok_or("usage: rustcut snapshot PROJECT.json TIME OUTPUT.png")?;
            let output = args
                .next()
                .ok_or("usage: rustcut snapshot PROJECT.json TIME OUTPUT.png")?;
            let project = Project::load_json(project_path)?;
            write_snapshot(&project, time, Path::new(&output))?;
            println!("snapshot: {output}");
        }
        Some("frames-export") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut frames-export PROJECT.json DIRECTORY [START END]")?;
            let directory = args
                .next()
                .ok_or("usage: rustcut frames-export PROJECT.json DIRECTORY [START END]")?;
            let range_start = args.next().and_then(|value| value.parse::<f64>().ok());
            let range_end = args.next().and_then(|value| value.parse::<f64>().ok());
            let count = export_frame_sequence(
                Path::new(&project_path),
                Path::new(&directory),
                range_start,
                range_end,
            )?;
            println!("exported {count} frames to {directory}");
        }
        Some("export") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut export PROJECT.json OUTPUT.mp4 [START END]")?;
            let output = args
                .next()
                .ok_or("usage: rustcut export PROJECT.json OUTPUT.mp4 [START END]")?;
            let mut positional = Vec::new();
            let mut codec = None;
            let mut preset = None;
            let mut crf = None;
            let mut size = None;
            let mut aspect = None;
            let mut watermark = None;
            let mut normalize = false;
            let mut quality = None;
            let mut output_fps = None;
            while let Some(value) = args.next() {
                match value.as_str() {
                    "--codec" => codec = args.next(),
                    "--preset" => preset = args.next(),
                    "--crf" => crf = args.next(),
                    "--size" => size = args.next(),
                    "--aspect" => aspect = args.next(),
                    "--watermark" => watermark = args.next(),
                    "--normalize" => normalize = true,
                    "--quality" => quality = args.next(),
                    "--fps" => {
                        if let Some(value) = args.next().and_then(|fps| fps.parse::<f64>().ok()) {
                            output_fps = Some(value);
                        }
                    }
                    _ if value.starts_with("--") => {
                        return Err(format!("unknown export flag: {value}").into());
                    }
                    _ => positional.push(value),
                }
            }
            let range_start = positional
                .first()
                .and_then(|value| value.parse::<f64>().ok());
            let range_end = positional
                .get(1)
                .and_then(|value| value.parse::<f64>().ok());
            let mut config = ExportConfig {
                export_start: range_start.filter(|value| *value > 0.0),
                export_end: range_end,
                ..ExportConfig::default()
            };
            if let Some(codec) = codec {
                config.video_codec = codec.clone();
                if codec.contains("prores") {
                    config.audio_codec = "pcm_s16le".into();
                }
            }
            let explicit_crf = crf.is_some();
            let explicit_preset = preset.is_some();
            if let Some(quality) = quality {
                // CapCut-style export quality shortcuts; explicit --crf or
                // --preset flags win when both are given.
                let (qcrf, qpreset) = match quality.as_str() {
                    "low" | "draft" => (32, "veryfast"),
                    "medium" | "normal" => (23, "medium"),
                    "high" => (16, "slow"),
                    "lossless" => (0, "slow"),
                    other => return Err(format!("unknown export quality: {other}").into()),
                };
                if !explicit_crf {
                    config.crf = qcrf;
                }
                if !explicit_preset {
                    config.preset = qpreset.into();
                }
            }
            if let Some(preset) = preset {
                config.preset = preset;
            }
            if let Some(crf) = crf.and_then(|value| value.parse::<u8>().ok()) {
                config.crf = crf;
            }
            if let Some(size) = size.and_then(|value| {
                let (width, height) = value.split_once('x')?;
                Some((width.parse().ok()?, height.parse().ok()?))
            }) {
                config.output_size = Some(size);
            }
            if let Some(aspect) = aspect {
                let Some((width, height)) = aspect.split_once(':') else {
                    return Err("--aspect expects WIDTH:HEIGHT, for example 9:16".into());
                };
                let width = width.parse::<u32>().map_err(|_| "invalid --aspect width")?;
                let height = height
                    .parse::<u32>()
                    .map_err(|_| "invalid --aspect height")?;
                if width == 0 || height == 0 {
                    return Err("--aspect dimensions must be positive".into());
                }
                config.output_aspect = Some((width, height));
            }
            if let Some(watermark) = watermark {
                config.watermark_text = Some(watermark);
            }
            if normalize {
                config.normalize_audio = true;
            }
            if let Some(fps) = output_fps {
                config.output_fps = Some(fps);
            }
            let project = Project::load_json(project_path)?;
            let is_gif = std::path::Path::new(&output)
                .extension()
                .and_then(|extension| extension.to_str())
                .map(|extension| extension.eq_ignore_ascii_case("gif"))
                .unwrap_or(false);
            let progress = std::sync::Arc::new(rustcut::render::ExportProgress::default());
            let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let reporter = progress.clone();
            let reporter_done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let reporter_flag = reporter_done.clone();
            let reporter_thread = std::thread::spawn(move || {
                let mut last = -1.0f32;
                while !reporter_flag.load(std::sync::atomic::Ordering::Relaxed) {
                    let fraction = reporter.fraction();
                    if (fraction - last).abs() > 0.02 {
                        eprintln!("export {:.0}% — {}", fraction * 100.0, reporter.stage());
                        last = fraction;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
            });
            let report = if is_gif {
                rustcut::render::export_gif_with_config(&project, &output, &config)?
            } else {
                rustcut::render::export_project_with_config_cancelled(
                    &project, &output, &config, cancelled, progress,
                )?
            };
            reporter_done.store(true, std::sync::atomic::Ordering::Relaxed);
            let _ = reporter_thread.join();
            println!(
                "exported {} ({} clips, {} gaps, {:.3}s)",
                report.output.display(),
                report.rendered_clips,
                report.gap_segments,
                report.duration_seconds
            );
        }
        Some("social-export") => {
            let project_path = args
                .next()
                .ok_or("usage: rustcut social-export PROJECT.json OUTPUT_DIR")?;
            let output_dir = args
                .next()
                .ok_or("usage: rustcut social-export PROJECT.json OUTPUT_DIR")?;
            let output_dir = PathBuf::from(output_dir);
            std::fs::create_dir_all(&output_dir)?;
            let project = Project::load_json(project_path)?;
            // CapCut-style multi-platform sharing targets. The vertical and
            // square versions crop the finished composition at export time,
            // so the source project remains untouched; use Studio's
            // auto-reframe first when the subject is not centered.
            let targets = [
                ("youtube-16x9.mp4", (1280, 720), None, 18u8),
                ("vertical-9x16.mp4", (720, 1280), Some((9u32, 16u32)), 20),
                ("square-1x1.mp4", (720, 720), Some((1u32, 1u32)), 20),
            ];
            for (name, size, aspect, crf) in targets {
                let output = output_dir.join(name);
                let config = ExportConfig {
                    output_size: Some(size),
                    output_aspect: aspect,
                    crf,
                    preset: "veryfast".into(),
                    normalize_audio: true,
                    ..ExportConfig::default()
                };
                eprintln!("social export {}…", output.display());
                let report = export_project_with_config(&project, &output, &config)?;
                println!(
                    "exported {} ({} clips, {} gaps, {:.3}s)",
                    report.output.display(),
                    report.rendered_clips,
                    report.gap_segments,
                    report.duration_seconds
                );
            }
        }
        Some("demo") => {
            let output = args
                .next()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("demo-export.mp4"));
            let project_path = output.with_extension("project.json");
            let (project, source) = demo_project(&output);
            ensure_demo_source(&source)?;
            project.save_json(&project_path)?;
            let report = export_project_with_config(&project, &output, &ExportConfig::default())?;
            println!("project: {}", project_path.display());
            println!(
                "exported {} ({} clips, {} gaps, {:.3}s)",
                report.output.display(),
                report.rendered_clips,
                report.gap_segments,
                report.duration_seconds
            );
        }
        other => {
            let usage = "rustcut — clean-room Rust video editor\n\nusage:\n  rustcut validate PROJECT.json\n  rustcut import MEDIA PROJECT.json [NAME]\n  rustcut inspect MEDIA\n  rustcut scenes MEDIA [THRESHOLD]\n  rustcut beats MEDIA\n  rustcut silences MEDIA [THRESHOLD_DB] [MIN_DURATION]\n  rustcut loudness MEDIA\n  rustcut captions-export PROJECT.json OUTPUT.(srt|vtt|ass)\n  rustcut captions-import INPUT.(srt|vtt|ass) PROJECT.json\n  rustcut cover-set PROJECT.json TIME\n  rustcut cover-export PROJECT.json OUTPUT.png\n  rustcut waveform MEDIA [BUCKETS]\n  rustcut audio PROJECT.json [CACHE_DIR]\n  rustcut edit PROJECT.json OPERATION [ARGS] [--out OUTPUT.json]\n  rustcut preview PROJECT.json TIME OUTPUT.ppm\n  rustcut snapshot PROJECT.json TIME OUTPUT.png\n  rustcut gpu-snapshot PROJECT.json TIME OUTPUT.png\n  rustcut export PROJECT.json OUTPUT.(mp4|mov|webm|gif) [START END] [--codec C] [--preset P] [--crf N] [--size WxH] [--aspect W:H] [--watermark T] [--normalize] [--quality low|medium|high|lossless] [--fps N]\n  rustcut gpu-export PROJECT.json OUTPUT.mp4 [START END]\n  rustcut audio-export PROJECT.json OUTPUT.(wav|mp3|m4a)\n  rustcut social-export PROJECT.json OUTPUT_DIR\n  rustcut frames-export PROJECT.json DIRECTORY [START END]\n  rustcut markers-export PROJECT.json OUTPUT.(txt|csv)\n  rustcut markers-import PROJECT.json MARKERS.(txt|csv) [--out OUTPUT.json]\n  rustcut edl-export PROJECT.json OUTPUT.edl\n  rustcut fcpxml-export PROJECT.json OUTPUT.fcpxml\n  rustcut fcpxml-import INPUT.fcpxml PROJECT.json\n  rustcut otio-export PROJECT.json OUTPUT.otio\n  rustcut otio-import INPUT.otio PROJECT.json\n  rustcut bundle PROJECT.json OUTPUT.tar.gz\n  rustcut unbundle INPUT.tar.gz DIRECTORY\n  rustcut demo [OUTPUT.mp4]";
            if matches!(other, Some("--help") | Some("-h") | Some("help")) {
                println!("{usage}");
                return Ok(());
            }
            eprintln!("{usage}");
            std::process::exit(2);
        }
    }
    Ok(())
}

fn parse_edit_operation(
    args: &[String],
    project: &Project,
) -> Result<EditCommand, Box<dyn std::error::Error>> {
    fn arg(
        args: &[String],
        index: usize,
        operation: &str,
    ) -> Result<String, Box<dyn std::error::Error>> {
        args.get(index)
            .cloned()
            .ok_or_else(|| format!("missing argument {index} for {operation}").into())
    }
    fn number(value: String, operation: &str) -> Result<f64, Box<dyn std::error::Error>> {
        value
            .parse::<f64>()
            .map_err(|_| format!("invalid numeric value for {operation}").into())
    }
    let operation = args
        .first()
        .ok_or("usage: rustcut edit PROJECT.json OPERATION [ARGS]")?;
    let clip_id = || arg(args, 1, operation);
    let existing_clip = |clip_id: &str| -> Result<(&str, f64, f64), Box<dyn std::error::Error>> {
        let (track, clip) = project
            .find_clip(clip_id)
            .ok_or_else(|| format!("clip not found: {clip_id}"))?;
        Ok((track.id.as_str(), clip.timeline_start, clip.end()))
    };
    Ok(match operation.as_str() {
        "split" => {
            let clip_id = clip_id()?;
            EditCommand::SplitClip {
                left_id: format!("{clip_id}-left"),
                right_id: format!("{clip_id}-right"),
                clip_id,
                at: number(arg(args, 2, operation)?, operation)?,
            }
        }
        "move" => {
            let clip_id = clip_id()?;
            let (track_id, _, _) = existing_clip(&clip_id)?;
            EditCommand::MoveClip {
                clip_id,
                target_track_id: track_id.into(),
                new_start: number(arg(args, 2, operation)?, operation)?,
            }
        }
        "trim-start" => {
            let clip_id = clip_id()?;
            let (_, _, end) = existing_clip(&clip_id)?;
            EditCommand::TrimClip {
                clip_id,
                new_timeline_start: number(arg(args, 2, operation)?, operation)?,
                new_end: end,
            }
        }
        "trim-end" => {
            let clip_id = clip_id()?;
            let (_, start, _) = existing_clip(&clip_id)?;
            EditCommand::TrimClip {
                clip_id,
                new_timeline_start: start,
                new_end: number(arg(args, 2, operation)?, operation)?,
            }
        }
        "opacity" => EditCommand::SetOpacity {
            clip_id: clip_id()?,
            opacity: number(arg(args, 2, operation)?, operation)?,
        },
        "volume" => EditCommand::SetVolume {
            clip_id: clip_id()?,
            volume: number(arg(args, 2, operation)?, operation)?,
        },
        "remove" => EditCommand::RemoveClip { clip_id: clip_id()? },
        "ripple-delete" => EditCommand::RippleDeleteClip { clip_id: clip_id()? },
        "slip" => EditCommand::SlipClip {
            clip_id: clip_id()?,
            source_delta: number(arg(args, 2, operation)?, operation)?,
        },
        "duplicate" => EditCommand::DuplicateClip { clip_id: clip_id()? },
        "speed" => EditCommand::SetSpeed {
            clip_id: clip_id()?,
            speed: number(arg(args, 2, operation)?, operation)?,
        },
        "reverse" => EditCommand::SetReverse {
            clip_id: clip_id()?,
            reverse: matches!(arg(args, 2, operation)?.as_str(), "1" | "true" | "on" | "yes"),
        },
        "animate" => {
            let clip_id = clip_id()?;
            let preset_name = arg(args, 2, operation)?;
            let preset = rustcut::commands::ClipAnimationPreset::from_name(&preset_name)
                .ok_or_else(|| format!("unknown animation preset: {preset_name}"))?;
            EditCommand::ApplyClipAnimation { clip_id, preset }
        }
        "loop" => EditCommand::SetLoopSource {
            clip_id: clip_id()?,
            loop_source: true,
        },
        "unloop" => EditCommand::SetLoopSource {
            clip_id: clip_id()?,
            loop_source: false,
        },
        "optical-flow" => EditCommand::SetOpticalFlow {
            clip_id: clip_id()?,
            optical_flow: matches!(arg(args, 2, operation)?.as_str(), "1" | "true" | "on" | "yes"),
        },
        "pan" => EditCommand::SetPan {
            clip_id: clip_id()?,
            pan: number(arg(args, 2, operation)?, operation)?,
        },
        "rename" => EditCommand::RenameClip {
            clip_id: clip_id()?,
            name: arg(args, 2, operation)?,
        },
        "enable" => EditCommand::SetClipEnabled {
            clip_id: clip_id()?,
            enabled: true,
        },
        "disable" => EditCommand::SetClipEnabled {
            clip_id: clip_id()?,
            enabled: false,
        },
        "fit-mode" => EditCommand::SetFitMode {
            clip_id: clip_id()?,
            fit_mode: match arg(args, 2, operation)?.as_str() {
                "fill" => rustcut::model::FitMode::Fill,
                "stretch" => rustcut::model::FitMode::Stretch,
                "blur-fill" | "blurfill" => rustcut::model::FitMode::BlurFill,
                _ => rustcut::model::FitMode::Fit,
            },
        },
        "close-gap" => {
            let clip_id = clip_id()?;
            let (track_id, start, _) = existing_clip(&clip_id)?;
            // CLI semantics: close the gap immediately before the clip. The
            // command expects `at` inside the gap, while the clip's own
            // start is already inside the clip — aim at the gap midpoint.
            let track = project
                .track(track_id)
                .ok_or_else(|| format!("track not found: {track_id}"))?;
            let previous_end = track
                .clips
                .iter()
                .filter(|clip| clip.end() <= start + 0.000_001)
                .map(rustcut::model::Clip::end)
                .fold(0.0_f64, f64::max);
            if start - previous_end <= 0.000_001 {
                return Err(format!("no gap before clip {clip_id}").into());
            }
            EditCommand::CloseGap {
                track_id: track_id.into(),
                at: (previous_end + start) / 2.0,
            }
        }
        "add-clip" => {
            let track_id = arg(args, 1, operation)?;
            let media_path = arg(args, 2, operation)?;
            let extension = std::path::Path::new(&media_path)
                .extension()
                .and_then(|extension| extension.to_str())
                .map(|extension| extension.to_ascii_lowercase())
                .unwrap_or_default();
            let media_type = match extension.as_str() {
                "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tiff" | "tif" => {
                    rustcut::model::AssetType::Image
                }
                "wav" | "mp3" | "m4a" | "aac" | "flac" | "ogg" => {
                    rustcut::model::AssetType::Audio
                }
                _ => rustcut::model::AssetType::Video,
            };
            let start = number(arg(args, 3, operation)?, operation)?;
            let duration = number(arg(args, 4, operation)?, operation)?;
            let clip_id = format!(
                "cli-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|time| time.as_nanos())
                    .unwrap_or(0)
            );
            EditCommand::AddClip {
                track_id,
                clip: rustcut::model::Clip::new_media(
                    clip_id, media_path, media_type, start, duration,
                ),
            }
        }
        "add-text" => {
            let track_id = arg(args, 1, operation)?;
            let text = arg(args, 2, operation)?;
            let start = number(arg(args, 3, operation)?, operation)?;
            let duration = number(arg(args, 4, operation)?, operation)?;
            let clip_id = format!(
                "cli-text-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|time| time.as_nanos())
                    .unwrap_or(0)
            );
            EditCommand::AddClip {
                track_id,
                clip: rustcut::model::Clip::new_text(clip_id, text, start, duration),
            }
        }
        "freeze" => {
            let clip_id = clip_id()?;
            let at = number(arg(args, 2, operation)?, operation)?;
            let duration = number(arg(args, 3, operation)?, operation)?;
            let freeze_image = std::env::temp_dir()
                .join(format!("rustcut-freeze-{}-{}.png", clip_id, std::process::id()));
            let clip_obj = project
                .tracks
                .iter()
                .flat_map(|track| track.clips.iter())
                .find(|clip| clip.id == clip_id)
                .ok_or_else(|| format!("clip not found: {clip_id}"))?;
            let clip_asset = clip_obj.asset.path.clone();
            let source_time = clip_obj.source_in + at * clip_obj.speed.max(0.000_001);
            let extracted = std::process::Command::new("ffmpeg")
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-ss",
                    &format!("{source_time:.6}"),
                    "-i",
                    &clip_asset,
                    "-frames:v",
                    "1",
                    "-y",
                    freeze_image.to_str().unwrap_or("freeze.png"),
                ])
                .output()?;
            if !extracted.status.success() {
                return Err(format!(
                    "freeze frame extraction failed: {}",
                    String::from_utf8_lossy(&extracted.stderr)
                        .lines()
                        .last()
                        .unwrap_or("unknown")
                )
                .into());
            }
            EditCommand::InsertFreezeFrame {
                left_id: format!("{clip_id}-left"),
                right_id: format!("{clip_id}-right"),
                freeze_id: format!("{clip_id}-freeze"),
                image_path: freeze_image.to_string_lossy().into_owned(),
                clip_id,
                at,
                duration,
            }
        }
        "effect" => {
            let clip_id = clip_id()?;
            let kind_name = arg(args, 2, operation)?;
            let (kind, params) = if kind_name == "custom" {
                let filter = arg(args, 3, operation)?;
                if !rustcut::model::valid_custom_filter(&filter) {
                    return Err(
                        "custom filters must be nonempty single-graph filter snippets without spaces, separators, labels, or quoting"
                            .into(),
                    );
                }
                (rustcut::model::EffectKind::Custom(filter), serde_json::Value::Null)
            } else {
                let kind: rustcut::model::EffectKind =
                    serde_json::from_value(serde_json::Value::String(kind_name.clone()))
                        .map_err(|_| format!("unknown effect kind: {kind_name}"))?;
                let params = args
                    .get(3)
                    .map(|raw| {
                        serde_json::from_str::<serde_json::Value>(raw)
                            .map_err(|error| format!("invalid effect params json: {error}"))
                    })
                    .transpose()?
                    .unwrap_or(serde_json::Value::Null);
                (kind, params)
            };
            let existing = project
                .tracks
                .iter()
                .flat_map(|track| track.clips.iter())
                .find(|clip| clip.id == clip_id)
                .ok_or_else(|| format!("clip not found: {clip_id}"))?;
            let mut effects = existing.effects.clone();
            let effect_id = format!(
                "cli-effect-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|time| time.as_nanos())
                    .unwrap_or(0)
            );
            effects.push(rustcut::model::Effect {
                id: effect_id,
                kind,
                enabled: true,
                params,
            });
            EditCommand::SetEffects { clip_id, effects }
        }
        "effect-clear" => EditCommand::SetEffects {
            clip_id: clip_id()?,
            effects: Vec::new(),
        },
        "keyframe" => {
            let clip_id = clip_id()?;
            let property = arg(args, 2, operation)?;
            let time = number(arg(args, 3, operation)?, operation)?;
            let value = number(arg(args, 4, operation)?, operation)?;
            let easing = match args.get(5).map(|name| name.as_str()) {
                Some("hold") => rustcut::model::Easing::Hold,
                Some("ease_in") | Some("ease-in") => rustcut::model::Easing::EaseIn,
                Some("ease_out") | Some("ease-out") => rustcut::model::Easing::EaseOut,
                Some("ease_in_out") | Some("ease-in-out") => rustcut::model::Easing::EaseInOut,
                _ => rustcut::model::Easing::Linear,
            };
            let existing = project
                .tracks
                .iter()
                .flat_map(|track| track.clips.iter())
                .find(|clip| clip.id == clip_id)
                .ok_or_else(|| format!("clip not found: {clip_id}"))?;
            let mut keyframes = existing.keyframes.clone();
            if let Some(track) = keyframes
                .iter_mut()
                .find(|track| track.property == property)
            {
                track.points.retain(|point| (point.time - time).abs() > 0.000_001);
                track.points.push(rustcut::model::Keyframe {
                    time,
                    value,
                    easing,
                    bezier: None,
                });
                track.points.sort_by(|a, b| a.time.total_cmp(&b.time));
            } else {
                keyframes.push(rustcut::model::KeyframeTrack {
                    property,
                    points: vec![rustcut::model::Keyframe {
                        time,
                        value,
                        easing,
                        bezier: None,
                    }],
                });
            }
            EditCommand::SetKeyframes { clip_id, keyframes }
        }
        "keyframe-clear" => {
            let clip_id = clip_id()?;
            let property = arg(args, 2, operation)?;
            let existing = project
                .tracks
                .iter()
                .flat_map(|track| track.clips.iter())
                .find(|clip| clip.id == clip_id)
                .ok_or_else(|| format!("clip not found: {clip_id}"))?;
            let keyframes = existing
                .keyframes
                .iter()
                .filter(|track| track.property != property)
                .cloned()
                .collect();
            EditCommand::SetKeyframes { clip_id, keyframes }
        }
        "roll-edit" => EditCommand::RollEdit {
            clip_id: clip_id()?,
            delta: number(arg(args, 2, operation)?, operation)?,
        },
        "slide-edit" => EditCommand::SlideEdit {
            clip_id: clip_id()?,
            delta: number(arg(args, 2, operation)?, operation)?,
        },
        "transition" => {
            let clip_id = clip_id()?;
            let kind_name = arg(args, 2, operation)?;
            let transition = if kind_name == "none" {
                None
            } else {
                let kind = rustcut::model::TransitionKind::from_name(&kind_name)
                    .ok_or_else(|| format!("unknown transition kind: {kind_name}"))?;
                let duration = number(arg(args, 3, operation)?, operation)?;
                let alignment = match args.get(4).map(String::as_str) {
                    None | Some("center") => rustcut::model::TransitionAlignment::Center,
                    Some("start") => rustcut::model::TransitionAlignment::Start,
                    Some("end") => rustcut::model::TransitionAlignment::End,
                    Some(other) => return Err(format!("unknown transition alignment: {other}").into()),
                };
                let base = format!("cli-transition-{clip_id}");
                Some(rustcut::model::Transition {
                    id: rustcut::commands::unique_transition_id(project, &base),
                    kind,
                    duration,
                    alignment,
                })
            };
            EditCommand::SetTransitionOut { clip_id, transition }
        }
        "ripple-insert" => EditCommand::RippleInsertTime {
            at: number(arg(args, 1, operation)?, operation)?,
            duration: number(arg(args, 2, operation)?, operation)?,
        },
        _ => {
            return Err(format!(
                "unknown edit operation {operation}; expected split/move/trim-start/trim-end/opacity/volume/pan/rename/remove/duplicate/ripple-delete/slip/speed/reverse/loop/unloop/optical-flow/enable/disable/fit-mode/close-gap/ripple-insert/add-clip/add-text/transition/effect/effect-clear/keyframe/keyframe-clear/freeze/animate/roll-edit/slide-edit/cut-silence/split-scenes"
            )
            .into())
        }
    })
}

fn insert_bundle_asset(
    asset_paths: &mut std::collections::BTreeMap<String, String>,
    path: &str,
) -> Option<String> {
    if path.is_empty() || !Path::new(path).exists() {
        return None;
    }
    if let Some(existing) = asset_paths.get(path) {
        return Some(existing.clone());
    }
    let index = asset_paths.len() + 1;
    let name = Path::new(path)
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("media.bin");
    let relative = format!("media/{index}-{name}");
    asset_paths.insert(path.to_string(), relative.clone());
    Some(relative)
}

fn collect_project_bundle_assets(
    project: &Project,
    asset_paths: &mut std::collections::BTreeMap<String, String>,
    compound_projects: &mut Vec<(String, String)>,
    visited_compounds: &mut std::collections::BTreeSet<PathBuf>,
    depth: usize,
) {
    for clip in project.tracks.iter().flat_map(|track| track.clips.iter()) {
        let clip_relative = insert_bundle_asset(asset_paths, &clip.asset.path);
        if let Some(font_file) = clip
            .text_style
            .as_ref()
            .and_then(|style| style.font_file.as_deref())
        {
            insert_bundle_asset(asset_paths, font_file);
        }
        if clip.asset.media_type == AssetType::Compound
            && depth < 16
            && let Some(relative) = clip_relative
        {
            let canonical = Path::new(&clip.asset.path)
                .canonicalize()
                .unwrap_or_else(|_| PathBuf::from(&clip.asset.path));
            if visited_compounds.insert(canonical)
                && let Ok(nested) = Project::load_json(&clip.asset.path)
            {
                compound_projects.push((clip.asset.path.clone(), relative));
                collect_project_bundle_assets(
                    &nested,
                    asset_paths,
                    compound_projects,
                    visited_compounds,
                    depth + 1,
                );
            }
        }
    }
    for asset in &project.media_pool {
        insert_bundle_asset(asset_paths, &asset.path);
    }
}

fn rewrite_compound_bundle_paths(
    project: &mut Project,
    asset_paths: &std::collections::BTreeMap<String, String>,
) {
    let rewrite = |path: &mut String| {
        if let Some(bundle_path) = asset_paths.get(path)
            && let Some(file_name) = Path::new(bundle_path)
                .file_name()
                .and_then(|value| value.to_str())
        {
            // Compound projects are stored beside every other resource in
            // media/, so their internal references are bare bundled filenames.
            *path = file_name.to_string();
        }
    };
    for track in &mut project.tracks {
        for clip in &mut track.clips {
            rewrite(&mut clip.asset.path);
            clip.asset.proxy_path = None;
            if let Some(style) = &mut clip.text_style
                && let Some(font_file) = &mut style.font_file
            {
                rewrite(font_file);
            }
        }
    }
    for asset in &mut project.media_pool {
        rewrite(&mut asset.path);
        asset.proxy_path = None;
    }
}

fn bundle_project(project_path: &Path, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut project = Project::load_json(project_path)?;
    let temporary = std::env::temp_dir().join(format!(
        "rustcut-bundle-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let media_dir = temporary.join("media");
    std::fs::create_dir_all(&media_dir)?;
    let mut asset_paths = std::collections::BTreeMap::new();
    let mut compound_projects = Vec::new();
    let mut visited_compounds = std::collections::BTreeSet::new();
    collect_project_bundle_assets(
        &project,
        &mut asset_paths,
        &mut compound_projects,
        &mut visited_compounds,
        0,
    );
    let compound_sources: std::collections::BTreeSet<&String> = compound_projects
        .iter()
        .map(|(source, _)| source)
        .collect();
    for (source, relative) in &asset_paths {
        if compound_sources.contains(source) {
            continue;
        }
        let target = temporary.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(source, target)?;
    }
    for (source, relative) in &compound_projects {
        let mut nested = Project::load_json(source)?;
        rewrite_compound_bundle_paths(&mut nested, &asset_paths);
        nested.save_json(temporary.join(relative))?;
    }
    for track in &mut project.tracks {
        for clip in &mut track.clips {
            if let Some(relative) = asset_paths.get(&clip.asset.path) {
                clip.asset.path = relative.clone();
                clip.asset.proxy_path = None;
            }
            if let Some(style) = &mut clip.text_style
                && let Some(font_file) = &mut style.font_file
                && let Some(relative) = asset_paths.get(font_file)
            {
                *font_file = relative.clone();
            }
        }
    }
    for asset in &mut project.media_pool {
        if let Some(relative) = asset_paths.get(&asset.path) {
            asset.path = relative.clone();
            asset.proxy_path = None;
        }
    }
    project.save_json(temporary.join("project.json"))?;
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let status = Command::new("tar")
        .args(["-czf"])
        .arg(output)
        .arg("-C")
        .arg(&temporary)
        .arg(".")
        .status()?;
    let _ = std::fs::remove_dir_all(&temporary);
    if !status.success() {
        return Err("tar bundle creation failed".into());
    }
    Ok(())
}

fn unbundle_project(
    bundle_path: &Path,
    directory: &Path,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    std::fs::create_dir_all(directory)?;
    let status = Command::new("tar")
        .args(["-xzf"])
        .arg(bundle_path)
        .arg("-C")
        .arg(directory)
        .status()?;
    if !status.success() {
        return Err("tar bundle extraction failed".into());
    }
    let project_path = directory.join("project.json");
    // Bundled resource paths are already project-relative (`media/...`). Keep
    // them that way instead of baking machine-specific absolute extraction
    // paths into the JSON; loading resolves them beside the extracted project.
    // Parse once here so corrupt/incomplete archives fail at extraction time.
    let _ = Project::load_json(&project_path)?;
    Ok(project_path)
}

fn parse_marker_time(value: &str) -> Option<f64> {
    let value = value.trim();
    if let Ok(seconds) = value.parse::<f64>() {
        return (seconds.is_finite() && seconds >= 0.0).then_some(seconds);
    }
    let parts: Vec<&str> = value.split(':').collect();
    let seconds: f64 = match parts.as_slice() {
        [minutes, seconds] => minutes.parse::<f64>().ok()? * 60.0 + seconds.parse::<f64>().ok()?,
        [hours, minutes, seconds] => {
            hours.parse::<f64>().ok()? * 3600.0
                + minutes.parse::<f64>().ok()? * 60.0
                + seconds.parse::<f64>().ok()?
        }
        _ => return None,
    };
    (seconds.is_finite() && seconds >= 0.0).then_some(seconds)
}

fn import_markers(
    project_path: &Path,
    input: &Path,
    output: &Path,
) -> Result<usize, Box<dyn std::error::Error>> {
    let mut project = Project::load_json(project_path)?;
    let text = std::fs::read_to_string(input)?;
    let csv = input
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("csv"));
    let mut imported = 0usize;
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if csv {
            if index == 0 && line.to_ascii_lowercase().starts_with("time") {
                continue;
            }
            let mut fields = line.splitn(3, ',');
            let Some(time) = fields.next().and_then(parse_marker_time) else {
                continue;
            };
            let raw_name = fields.next().unwrap_or("marker").trim();
            let unquoted = raw_name
                .strip_prefix('"')
                .and_then(|name| name.strip_suffix('"'))
                .unwrap_or(raw_name);
            let name = unquoted.replace("\"\"", "\"");
            let color = fields
                .next()
                .map(str::trim)
                .filter(|color| color.starts_with('#') && color.len() <= 9)
                .unwrap_or("#ffcc00");
            project.markers.push(rustcut::model::Marker {
                id: format!("marker-{}-{imported}", project.markers.len()),
                name: if name.is_empty() {
                    "marker".into()
                } else {
                    name
                },
                time,
                color: color.to_string(),
            });
            imported += 1;
        } else {
            let Some((time_text, name)) = line.split_once(char::is_whitespace) else {
                continue;
            };
            let Some(time) = parse_marker_time(time_text) else {
                continue;
            };
            project.markers.push(rustcut::model::Marker {
                id: format!("marker-{}-{imported}", project.markers.len()),
                name: {
                    let name = name.trim();
                    if name.is_empty() {
                        "marker".into()
                    } else {
                        name.to_string()
                    }
                },
                time,
                color: "#ffcc00".into(),
            });
            imported += 1;
        }
    }
    project.save_json(output)?;
    Ok(imported)
}

fn export_markers(project_path: &Path, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let project = Project::load_json(project_path)?;
    let mut markers = project.markers.clone();
    markers.sort_by(|left, right| left.time.total_cmp(&right.time));
    let csv = output
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("csv"));
    let mut text = String::new();
    if csv {
        text.push_str("time_seconds,name,color\n");
    }
    for marker in markers {
        if csv {
            let escaped = marker.name.replace('"', "\"\"");
            text.push_str(&format!(
                "{:.3},\"{}\",{}\n",
                marker.time, escaped, marker.color
            ));
        } else {
            let total = marker.time.max(0.0);
            let hours = total as u64 / 3600;
            let minutes = (total as u64 / 60) % 60;
            let seconds = total % 60.0;
            if hours > 0 {
                text.push_str(&format!(
                    "{hours:02}:{minutes:02}:{seconds:05.2} {}\n",
                    marker.name
                ));
            } else {
                text.push_str(&format!("{minutes:02}:{seconds:05.2} {}\n", marker.name));
            }
        }
    }
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(output, text)?;
    Ok(())
}

fn write_rgba_png(
    rgba: &[u8],
    width: u32,
    height: u32,
    output: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let raw_path = output.with_extension(format!("gpu-{}.raw", std::process::id()));
    std::fs::write(&raw_path, rgba)?;
    let result = Command::new("ffmpeg")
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
            &format!("{width}x{height}"),
            "-i",
            &raw_path.to_string_lossy(),
            "-frames:v",
            "1",
        ])
        .arg(output)
        .output()?;
    let _ = std::fs::remove_file(&raw_path);
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr)
            .trim()
            .to_owned()
            .into());
    }
    Ok(())
}

fn export_frame_sequence(
    project_path: &Path,
    directory: &Path,
    range_start: Option<f64>,
    range_end: Option<f64>,
) -> Result<usize, Box<dyn std::error::Error>> {
    let project = Project::load_json(project_path)?;
    std::fs::create_dir_all(directory)?;
    let temporary = directory.join(format!(".sequence-export-{}.mp4", std::process::id()));
    let config = ExportConfig {
        export_start: range_start.filter(|value| *value > 0.0),
        export_end: range_end,
        ..ExportConfig::default()
    };
    let export_result = export_project_with_config(&project, &temporary, &config);
    if let Err(error) = export_result {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.into());
    }
    for entry in std::fs::read_dir(directory)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("frame-") && name.ends_with(".png") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let pattern = directory.join("frame-%06d.png");
    let fps = format!("fps={}", project.frame_rate.max(1.0));
    let result = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(&temporary)
        .args(["-vf", &fps, "-start_number", "0"])
        .arg(&pattern)
        .output()?;
    let _ = std::fs::remove_file(&temporary);
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr)
            .trim()
            .to_owned()
            .into());
    }
    let count = std::fs::read_dir(directory)?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry.file_name().to_string_lossy().starts_with("frame-")
                && entry.file_name().to_string_lossy().ends_with(".png")
        })
        .count();
    Ok(count)
}

fn write_snapshot(
    project: &Project,
    time: f64,
    output: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let ppm = render_preview_ppm(project, time, &ExportConfig::default())?;
    let temporary = output.with_extension(format!(
        "snapshot-{}-{}.ppm",
        std::process::id(),
        (time * 1000.0).round() as u64
    ));
    std::fs::write(&temporary, ppm)?;
    let result = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .arg("-i")
        .arg(&temporary)
        .arg(output)
        .output()?;
    let _ = std::fs::remove_file(&temporary);
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr)
            .trim()
            .to_owned()
            .into());
    }
    Ok(())
}

fn clip_count(project: &Project) -> usize {
    project.tracks.iter().map(|track| track.clips.len()).sum()
}

fn import_project(path: &Path, name: &str) -> Result<Project, Box<dyn std::error::Error>> {
    let info = probe_media_lenient(path)?;
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| value.to_ascii_lowercase())
        .unwrap_or_default();
    let media_type = if matches!(
        extension.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tiff" | "tif"
    ) {
        AssetType::Image
    } else if info.has_video() {
        AssetType::Video
    } else if info.has_audio() {
        AssetType::Audio
    } else {
        return Err("media has neither video nor audio streams".into());
    };
    if media_type != AssetType::Image && info.duration <= 0.000_001 {
        return Err("media duration is missing or empty".into());
    }
    let mut project = Project::new("imported-project", name, 1280, 720, 30.0);
    if let (Some(width), Some(height)) = (info.width, info.height) {
        project.canvas.width = width - width % 2;
        project.canvas.height = height - height % 2;
    }
    if let Some(frame_rate) = info.frame_rate {
        project.frame_rate = frame_rate;
    }
    let clip = Clip {
        id: "clip-1".into(),
        name: path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("imported clip")
            .into(),
        enabled: true,
        color: None,
        asset: AssetRef {
            path: path.to_string_lossy().into_owned(),
            proxy_path: None,
            media_type,
        },
        text_content: None,
        text_style: None,
        timeline_start: 0.0,
        duration: if media_type == AssetType::Image && info.duration <= 0.000_001 {
            5.0
        } else {
            info.duration
        },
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
        blend_mode: rustcut::model::BlendMode::Normal,
        transform: Transform::default(),
        opacity: 1.0,
        volume: 1.0,
        pan: 0.0,
        effects: Vec::new(),
        keyframes: Vec::new(),
        group_id: None,
    };
    let kind = match clip.asset.media_type {
        AssetType::Video => TrackKind::Video,
        AssetType::Audio => TrackKind::Audio,
        AssetType::Image | AssetType::Generated | AssetType::Compound | AssetType::Lottie => {
            TrackKind::Video
        }
        AssetType::Text => TrackKind::Text,
    };
    project.tracks.push(Track {
        id: "track-1".into(),
        name: "Imported media".into(),
        kind,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![clip],
    });
    project.validate()?;
    Ok(project)
}

fn demo_project(output: &Path) -> (Project, PathBuf) {
    let source = output
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("demo-src.mp4");
    let mut project = Project::new("demo-project", "Rustcut demo", 1280, 720, 30.0);
    let mut track = Track {
        id: "video-main".into(),
        name: "Main video".into(),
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
    };
    track.clips.push(make_clip(
        "clip-a",
        "Opening",
        &source,
        0.0,
        2.0,
        0.0,
        1.0,
        vec![Effect {
            id: "fx-fade-in".into(),
            kind: EffectKind::FadeIn,
            enabled: true,
            params: json!({"duration": 0.4}),
        }],
    ));
    track.clips.push(make_clip(
        "clip-b",
        "Color pass",
        &source,
        3.0,
        2.0,
        3.0,
        1.0,
        vec![
            Effect {
                id: "fx-contrast".into(),
                kind: EffectKind::Contrast,
                enabled: true,
                params: json!({"amount": 1.18}),
            },
            Effect {
                id: "fx-saturation".into(),
                kind: EffectKind::Saturation,
                enabled: true,
                params: json!({"amount": 1.35}),
            },
        ],
    ));
    track.clips.push(make_clip(
        "clip-c",
        "Fast close",
        &source,
        5.0,
        1.5,
        5.5,
        1.3,
        vec![Effect {
            id: "fx-fade-out".into(),
            kind: EffectKind::FadeOut,
            enabled: true,
            params: json!({"duration": 0.35}),
        }],
    ));
    project.tracks.push(track);

    let mut overlay_clip = make_clip(
        "overlay-pip",
        "Picture in picture",
        &source,
        3.2,
        1.8,
        1.0,
        1.0,
        Vec::new(),
    );
    overlay_clip.transform.x = 390.0;
    overlay_clip.transform.y = -210.0;
    overlay_clip.transform.scale_x = 0.28;
    overlay_clip.transform.scale_y = 0.28;
    overlay_clip.transform.rotation_degrees = -8.0;
    overlay_clip.opacity = 0.92;
    project.tracks.push(Track {
        id: "video-overlay".into(),
        name: "Overlay video".into(),
        kind: TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![overlay_clip],
    });

    let mut title = make_clip(
        "text-title",
        "Title",
        &source,
        3.1,
        2.3,
        0.0,
        1.0,
        Vec::new(),
    );
    title.asset.media_type = AssetType::Text;
    title.asset.path.clear();
    title.text_content = Some("RUSTCUT EXPORT".into());
    title.text_style = Some(rustcut::model::TextStyle {
        font_size: 54.0,
        ..Default::default()
    });
    title.transform.y = 250.0;
    title.transform.scale_x = 0.9;
    project.tracks.push(Track {
        id: "text-main".into(),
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
        clips: vec![title],
    });

    let mut music = make_clip(
        "audio-bed",
        "Audio bed",
        &source,
        0.0,
        6.5,
        0.0,
        1.0,
        Vec::new(),
    );
    music.asset.media_type = AssetType::Audio;
    music.volume = 0.22;
    project.tracks.push(Track {
        id: "audio-main".into(),
        name: "Audio".into(),
        kind: TrackKind::Audio,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![music],
    });
    (project, source)
}

#[allow(clippy::too_many_arguments)]
fn make_clip(
    id: &str,
    name: &str,
    source: &Path,
    timeline_start: f64,
    duration: f64,
    source_in: f64,
    speed: f64,
    effects: Vec<Effect>,
) -> Clip {
    Clip {
        id: id.into(),
        name: name.into(),
        enabled: true,
        color: None,
        asset: AssetRef {
            path: source.to_string_lossy().into_owned(),
            proxy_path: None,
            media_type: AssetType::Video,
        },
        text_content: None,
        text_style: None,
        timeline_start,
        duration,
        source_in,
        speed,
        maintain_pitch: true,
        reverse: false,
        loop_source: false,
        freeze_frame: None,
        optical_flow: false,
        fit_mode: rustcut::model::FitMode::Fit,
        crop: Crop::default(),
        mask: None,
        transition_out: None,
        blend_mode: rustcut::model::BlendMode::Normal,
        transform: Transform::default(),
        opacity: 1.0,
        volume: 0.85,
        pan: 0.0,
        effects,
        keyframes: Vec::<KeyframeTrack>::new(),
        group_id: None,
    }
}

fn ensure_demo_source(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=1280x720:rate=30:duration=8",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=8",
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(path)
        .status()?;
    if !status.success() {
        return Err("failed to generate demo source with ffmpeg".into());
    }
    Ok(())
}
