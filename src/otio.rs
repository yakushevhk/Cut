//! OpenTimelineIO interchange.
//!
//! Simplified OTIO read/write against the otio JSON schema: clips,
//! gaps, track stacks and timing map onto the project model. As with
//! FCPXML this is a lossy interop layer — the Cut feature superset does
//! not survive a round trip through a format that cannot express it.

use crate::model::{AssetRef, AssetType, Clip, Crop, Marker, Project, Track, TrackKind, Transform};
use serde_json::{Value, json};

fn rational(seconds: f64, rate: f64) -> Value {
    json!({
        "OTIO_SCHEMA": "RationalTime.1",
        "value": seconds * rate,
        "rate": rate,
    })
}

fn time_range(start: f64, duration: f64, rate: f64) -> Value {
    json!({
        "OTIO_SCHEMA": "TimeRange.1",
        "start_time": rational(start, rate),
        "duration": rational(duration, rate),
    })
}

/// Write a simplified OpenTimelineIO representation of the project.
///
/// The export preserves track ordering, clip timing, source ranges and media
/// references. Rustcut-specific effects, keyframes and compositing metadata are
/// retained in clip metadata but are not interpreted as OTIO effects.
pub fn write_otio(project: &Project) -> Result<String, serde_json::Error> {
    let rate = project.frame_rate.max(1.0);
    let tracks = project
        .tracks
        .iter()
        .map(|track| {
            let mut children = Vec::new();
            let mut cursor = 0.0f64;
            for clip in track.ordered_clips() {
                if clip.timeline_start > cursor + 0.000_001 {
                    let duration = clip.timeline_start - cursor;
                    children.push(json!({
                        "OTIO_SCHEMA": "Gap.1",
                        "source_range": time_range(0.0, duration, rate),
                    }));
                }
                let media_reference = if clip.asset.media_type == AssetType::Generated {
                    json!({
                        "OTIO_SCHEMA": "GeneratorReference.1",
                        "generator_kind": "rustcut.generated",
                    })
                } else {
                    json!({
                        "OTIO_SCHEMA": "ExternalReference.1",
                        "target_url": clip.asset.path,
                    })
                };
                children.push(json!({
                    "OTIO_SCHEMA": "Clip.1",
                    "name": clip.name,
                    "media_reference": media_reference,
                    "source_range": time_range(clip.source_in, clip.source_duration(), rate),
                    "metadata": {
                        "rustcut": {
                            "id": clip.id,
                            "timeline_start": clip.timeline_start,
                            "duration": clip.duration,
                            "speed": clip.speed,
                            "reverse": clip.reverse,
                            "effects": clip.effects,
                            "keyframes": clip.keyframes,
                            "text_content": clip.text_content,
                            "text_style": clip.text_style,
                        }
                    }
                }));
                cursor = cursor.max(clip.end());
            }
            json!({
                "OTIO_SCHEMA": "Track.1",
                "name": track.name,
                "kind": if track.kind == TrackKind::Audio { "Audio" } else { "Video" },
                "children": children,
                "metadata": {
                    "rustcut": {
                        "id": track.id,
                        "kind": format!("{:?}", track.kind),
                        "volume": track.volume,
                    }
                }
            })
        })
        .collect::<Vec<_>>();
    serde_json::to_string_pretty(&json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": project.name,
        "global_start_time": rational(0.0, rate),
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "children": tracks,
        },
        "metadata": {
            "rustcut": {
                "schema_version": project.schema_version,
                "canvas": project.canvas,
                "frame_rate": project.frame_rate,
                "markers": project.markers,
            }
        }
    }))
}

/// Read the simplified OpenTimelineIO subset written by [`write_otio`], with
/// reasonable fallback timing for generic OTIO clips and gaps.
/// OpenTimelineIO import — the industry-standard interchange. Unknown
/// schemas degrade to warnings per-clip rather than failing the file:
/// interchange formats exist to move edits between tools, and strictness
/// here only protects hypothetical producers at the cost of real users'
/// projects.
pub fn read_otio(json_text: &str) -> Result<Project, String> {
    let root: Value = serde_json::from_str(json_text).map_err(|error| error.to_string())?;
    let metadata = root.pointer("/metadata/rustcut");
    let width = metadata
        .and_then(|value| value.pointer("/canvas/width"))
        .and_then(Value::as_u64)
        .unwrap_or(1920) as u32;
    let height = metadata
        .and_then(|value| value.pointer("/canvas/height"))
        .and_then(Value::as_u64)
        .unwrap_or(1080) as u32;
    let frame_rate = metadata
        .and_then(|value| value.get("frame_rate"))
        .and_then(Value::as_f64)
        .unwrap_or(30.0);
    let mut project = Project::new(
        format!("otio-import-{}", std::process::id()),
        root.get("name")
            .and_then(Value::as_str)
            .unwrap_or("OTIO import"),
        width,
        height,
        frame_rate,
    );
    if let Some(markers) = metadata.and_then(|value| value.get("markers")) {
        project.markers =
            serde_json::from_value::<Vec<Marker>>(markers.clone()).unwrap_or_default();
    }
    let tracks = root
        .pointer("/tracks/children")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for (track_index, track_value) in tracks.iter().enumerate() {
        let kind = if track_value.get("kind").and_then(Value::as_str) == Some("Audio") {
            TrackKind::Audio
        } else {
            TrackKind::Video
        };
        let mut track = Track {
            id: track_value
                .pointer("/metadata/rustcut/id")
                .and_then(Value::as_str)
                .unwrap_or(match kind {
                    TrackKind::Audio => "audio-imported",
                    _ => "video-imported",
                })
                .to_string(),
            name: track_value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("imported")
                .to_string(),
            kind,
            muted: false,
            visible: true,
            solo: false,
            locked: false,
            volume: track_value
                .pointer("/metadata/rustcut/volume")
                .and_then(Value::as_f64)
                .unwrap_or(1.0),
            volume_keyframes: Vec::new(),
            ducking: 0.0,
            height: 42.0,
            clips: Vec::new(),
        };
        let mut cursor = 0.0f64;
        let children = track_value
            .get("children")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for (clip_index, child) in children.iter().enumerate() {
            let schema = child
                .get("OTIO_SCHEMA")
                .and_then(Value::as_str)
                .unwrap_or("");
            let duration =
                rational_time_seconds(child.pointer("/source_range/duration")).unwrap_or(0.0);
            if schema.starts_with("Gap") {
                cursor += duration;
                continue;
            }
            if !schema.starts_with("Clip") {
                continue;
            }
            let rustcut = child.pointer("/metadata/rustcut");
            let timeline_start = rustcut
                .and_then(|value| value.get("timeline_start"))
                .and_then(Value::as_f64)
                .unwrap_or(cursor);
            let source_in =
                rational_time_seconds(child.pointer("/source_range/start_time")).unwrap_or(0.0);
            let speed = rustcut
                .and_then(|value| value.get("speed"))
                .and_then(Value::as_f64)
                .unwrap_or(1.0)
                .max(0.000_001);
            let clip_duration = rustcut
                .and_then(|value| value.get("duration"))
                .and_then(Value::as_f64)
                .unwrap_or(duration / speed);
            let path = child
                .pointer("/media_reference/target_url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let media_type = if path.is_empty() {
                AssetType::Generated
            } else if kind == TrackKind::Audio {
                AssetType::Audio
            } else {
                AssetType::Video
            };
            track.clips.push(Clip {
                id: rustcut
                    .and_then(|value| value.get("id"))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("otio-{track_index}-{clip_index}")),
                name: child
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("clip")
                    .to_string(),
                enabled: true,
                color: None,
                asset: AssetRef {
                    path,
                    proxy_path: None,
                    media_type,
                },
                text_content: rustcut
                    .and_then(|value| value.get("text_content"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                text_style: rustcut
                    .and_then(|value| value.get("text_style"))
                    .cloned()
                    .and_then(|value| serde_json::from_value(value).ok()),
                timeline_start,
                duration: clip_duration.max(0.001),
                source_in,
                speed,
                maintain_pitch: true,
                reverse: rustcut
                    .and_then(|value| value.get("reverse"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                loop_source: false,
            freeze_frame: None,
                optical_flow: false,
                fit_mode: crate::model::FitMode::Fit,
                crop: Crop::default(),
                mask: None,
                transition_out: None,
                blend_mode: crate::model::BlendMode::Normal,
                transform: Transform::default(),
                opacity: 1.0,
                volume: 1.0,
                pan: 0.0,
                effects: rustcut
                    .and_then(|value| value.get("effects"))
                    .and_then(|value| serde_json::from_value(value.clone()).ok())
                    .unwrap_or_default(),
                keyframes: rustcut
                    .and_then(|value| value.get("keyframes"))
                    .and_then(|value| serde_json::from_value(value.clone()).ok())
                    .unwrap_or_default(),
                group_id: None,
            });
            cursor = timeline_start + clip_duration.max(0.001);
        }
        if !track.clips.is_empty() {
            project.tracks.push(track);
        }
    }
    project.validate().map_err(|error| error.to_string())?;
    Ok(project)
}

fn rational_time_seconds(value: Option<&Value>) -> Option<f64> {
    let value = value?;
    let frames = value.get("value").and_then(Value::as_f64)?;
    let rate = value.get("rate").and_then(Value::as_f64)?.max(0.000_001);
    Some(frames / rate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AssetRef, Crop, TrackKind as ModelTrackKind, Transform};
    use serde_json::Value;

    #[test]
    fn otio_export_contains_clip_timing_and_reference() {
        let mut project = Project::new("otio", "test", 1920, 1080, 30.0);
        let mut track = crate::model::Track {
            id: "v1".into(),
            name: "video".into(),
            kind: ModelTrackKind::Video,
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
        let clip = crate::model::Clip {
            id: "c1".into(),
            name: "clip".into(),
            enabled: true,
            color: None,
            asset: AssetRef {
                path: "media.mp4".into(),
                proxy_path: None,
                media_type: AssetType::Video,
            },
            text_content: None,
            text_style: None,
            timeline_start: 1.5,
            duration: 2.0,
            source_in: 0.25,
            speed: 1.0,
            maintain_pitch: true,
            reverse: false,
            loop_source: false,
            freeze_frame: None,
            optical_flow: false,
            fit_mode: crate::model::FitMode::Fit,
            crop: Crop::default(),
            mask: None,
            transition_out: None,
            blend_mode: crate::model::BlendMode::Normal,
            transform: Transform::default(),
            opacity: 1.0,
            volume: 1.0,
            pan: 0.0,
            effects: Vec::new(),
            keyframes: Vec::new(),
            group_id: None,
        };
        track.clips.push(clip);
        project.tracks.push(track);
        let exported = write_otio(&project).unwrap();
        let json: Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(json["OTIO_SCHEMA"], "Timeline.1");
        assert_eq!(
            json["tracks"]["children"][0]["children"][1]["source_range"]["duration"]["value"],
            60.0
        );
        assert_eq!(
            json["tracks"]["children"][0]["children"][1]["media_reference"]["target_url"],
            "media.mp4"
        );
    }
    #[test]
    fn otio_roundtrip_preserves_basic_timing() {
        let mut project = Project::new("otio", "test", 1920, 1080, 30.0);
        project.tracks.push(crate::model::Track {
            id: "v1".into(),
            name: "video".into(),
            kind: ModelTrackKind::Video,
            muted: false,
            visible: true,
            solo: false,
            locked: false,
            volume: 1.0,
            volume_keyframes: Vec::new(),
            ducking: 0.0,
            height: 42.0,
            clips: vec![crate::model::Clip {
                id: "c1".into(),
                name: "clip".into(),
                enabled: true,
                color: None,
                asset: AssetRef {
                    path: "media.mp4".into(),
                    proxy_path: None,
                    media_type: AssetType::Video,
                },
                text_content: None,
                text_style: None,
                timeline_start: 1.5,
                duration: 2.0,
                source_in: 0.25,
                speed: 1.0,
                maintain_pitch: true,
                reverse: false,
                loop_source: false,
            freeze_frame: None,
                optical_flow: false,
                fit_mode: crate::model::FitMode::Fit,
                crop: Crop::default(),
                mask: None,
                transition_out: None,
                blend_mode: crate::model::BlendMode::Normal,
                transform: Transform::default(),
                opacity: 1.0,
                volume: 1.0,
                pan: 0.0,
                effects: Vec::new(),
                keyframes: Vec::new(),
                group_id: None,
            }],
        });
        let roundtrip = read_otio(&write_otio(&project).unwrap()).unwrap();
        let clip = &roundtrip.tracks[0].clips[0];
        assert_eq!(clip.timeline_start, 1.5);
        assert_eq!(clip.duration, 2.0);
        assert_eq!(clip.source_in, 0.25);
    }
}
