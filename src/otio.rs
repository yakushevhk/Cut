use crate::model::{AssetType, Project, TrackKind};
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
            reverse: false,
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
}
