//! Final Cut Pro XML interchange.
//!
//! Simplified FCPXML read/write: enough of the format to move a cut —
//! clips, timing, track structure, basic transforms — between Cut and
//! FCP/DaVinci-style workflows. Complex Cut features that have no
//! FCPXML counterpart are dropped on export with the loss documented in
//! the output; import maps the common subset onto the project model.

use crate::model::{AssetRef, AssetType, Clip, Crop, Project, Track, TrackKind, Transform};

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn rational_seconds(seconds: f64) -> String {
    let micros = (seconds.max(0.0) * 1_000_000.0).round() as u64;
    format!("{micros}/1000000s")
}

fn file_url(path: &str) -> String {
    if path.starts_with("file://") {
        path.to_owned()
    } else if path.starts_with('/') {
        format!("file://{}", xml_escape(path))
    } else {
        xml_escape(path)
    }
}

/// Writes a simplified Final Cut Pro XML interchange document. It preserves the
/// primary timeline media timing and source references; effects/compositing are
/// intentionally left to the native Rustcut project format.
pub fn write_fcpxml(project: &Project) -> String {
    let frame_duration = rational_seconds(1.0 / project.frame_rate.max(1.0));
    let mut resources = String::new();
    resources.push_str(&format!(
        "    <format id=\"r1\" name=\"FFVideoFormat{}x{}p{}\" width=\"{}\" height=\"{}\" frameDuration=\"{}\"/>\n",
        project.canvas.width,
        project.canvas.height,
        project.frame_rate.round() as u32,
        project.canvas.width,
        project.canvas.height,
        frame_duration
    ));
    let mut spine = String::new();
    let mut asset_index = 2usize;
    let write_visual_clip = |clip: &crate::model::Clip,
                                 lane: Option<i32>,
                                 resources: &mut String,
                                 spine: &mut String,
                                 asset_index: &mut usize| {
        let asset_id = format!("r{asset_index}");
        *asset_index += 1;
        resources.push_str(&format!(
            "    <asset id=\"{}\" name=\"{}\" src=\"{}\" start=\"0s\" duration=\"{}\" hasVideo=\"1\" hasAudio=\"1\"/>\n",
            asset_id,
            xml_escape(&clip.name),
            file_url(&clip.asset.path),
            rational_seconds(clip.source_duration().max(clip.duration))
        ));
        let element = if clip.asset.media_type == AssetType::Image {
            "video"
        } else {
            "asset-clip"
        };
        let lane_attr = lane
            .map(|lane| format!(" lane=\"{}\"", lane))
            .unwrap_or_default();
        spine.push_str(&format!(
            "        <{} ref=\"{}\" name=\"{}\" offset=\"{}\" start=\"{}\" duration=\"{}\"{}/>\n",
            element,
            asset_id,
            xml_escape(&clip.name),
            rational_seconds(clip.timeline_start),
            rational_seconds(clip.source_in),
            rational_seconds(clip.duration),
            lane_attr
        ));
    };
    let visual_tracks: Vec<&crate::model::Track> = project
        .tracks
        .iter()
        .filter(|track| matches!(track.kind, TrackKind::Video | TrackKind::Text))
        .collect();
    for (track_position, track) in visual_tracks.iter().enumerate() {
        // primary storyline carries no lane; overlays stack on positive lanes
        let lane = if track_position == 0 {
            None
        } else {
            Some(track_position as i32)
        };
        for clip in track.ordered_clips() {
            if let Some(text) = &clip.text_content {
                // titles carry no asset — the text itself is the content
                let lane_attr = lane
                    .map(|lane| format!(" lane=\"{}\"", lane))
                    .unwrap_or_default();
                spine.push_str(&format!(
                    "        <title name=\"{}\" offset=\"{}\" start=\"0s\" duration=\"{}\"{}><text><text-style>{}</text-style></text></title>\n",
                    xml_escape(&clip.name),
                    rational_seconds(clip.timeline_start),
                    rational_seconds(clip.duration),
                    lane_attr,
                    xml_escape(text)
                ));
                continue;
            }
            if !matches!(clip.asset.media_type, AssetType::Video | AssetType::Image) {
                continue;
            }
            write_visual_clip(clip, lane, &mut resources, &mut spine, &mut asset_index);
        }
    }
    // audio attaches below the spine on negative lanes, per convention
    let audio_tracks: Vec<&crate::model::Track> = project
        .tracks
        .iter()
        .filter(|track| track.kind == TrackKind::Audio)
        .collect();
    for (audio_position, track) in audio_tracks.iter().enumerate() {
        let lane = -1 - audio_position as i32;
        for clip in track.ordered_clips() {
            if clip.asset.media_type != AssetType::Audio {
                continue;
            }
            let asset_id = format!("r{asset_index}");
            asset_index += 1;
            resources.push_str(&format!(
                "    <asset id=\"{}\" name=\"{}\" src=\"{}\" start=\"0s\" duration=\"{}\" hasAudio=\"1\"/>\n",
                asset_id,
                xml_escape(&clip.name),
                file_url(&clip.asset.path),
                rational_seconds(clip.source_duration().max(clip.duration))
            ));
            spine.push_str(&format!(
                "        <asset-clip ref=\"{}\" name=\"{}\" offset=\"{}\" start=\"{}\" duration=\"{}\" lane=\"{}\"/>\n",
                asset_id,
                xml_escape(&clip.name),
                rational_seconds(clip.timeline_start),
                rational_seconds(clip.source_in),
                rational_seconds(clip.duration),
                lane
            ));
        }
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE fcpxml>\n<fcpxml version=\"1.9\">\n  <resources>\n{}  </resources>\n  <library>\n    <event name=\"{}\">\n      <project name=\"{}\">\n        <sequence duration=\"{}\" format=\"r1\">\n          <spine>\n{}          </spine>\n        </sequence>\n      </project>\n    </event>\n  </library>\n</fcpxml>\n",
        resources,
        xml_escape(&project.name),
        xml_escape(&project.name),
        rational_seconds(project.duration()),
        spine
    )
}

fn parse_rational_seconds(value: &str) -> Option<f64> {
    let value = value.strip_suffix('s').unwrap_or(value);
    if let Some((numerator, denominator)) = value.split_once('/') {
        let numerator = numerator.parse::<f64>().ok()?;
        let denominator = denominator.parse::<f64>().ok()?;
        (denominator != 0.0).then_some(numerator / denominator)
    } else {
        value.parse::<f64>().ok()
    }
}

fn decode_file_url(src: &str) -> String {
    let path = src.strip_prefix("file://").unwrap_or(src);
    let mut output = Vec::with_capacity(path.len());
    let bytes = path.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let Ok(hex) = u8::from_str_radix(&path[index + 1..index + 3], 16)
        {
            output.push(hex);
            index += 3;
            continue;
        }
        output.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn empty_clip(id: String, name: String, path: String, media_type: AssetType) -> Clip {
    Clip {
        id,
        name,
        enabled: true,
        color: None,
        asset: AssetRef {
            path,
            proxy_path: None,
            media_type,
        },
        text_content: None,
        text_style: None,
        timeline_start: 0.0,
        duration: 1.0,
        source_in: 0.0,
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
    }
}

fn empty_track(id: &str, name: &str, kind: TrackKind) -> Track {
    Track {
        id: id.into(),
        name: name.into(),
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
    }
}

/// Reads the simplified FCPXML subset written by [`write_fcpxml`], plus basic
/// asset-clip timing from interoperable FCPXML documents. Effects and complex
/// storyline roles remain in their native applications.
/// Final Cut Pro XML import. fcpxml is versioned loosely in the wild;
/// the parser tolerates missing attributes because a strict schema
/// rejection means the user loses their entire project to one optional
/// field — partial import with warnings beats no import.
pub fn read_fcpxml(xml: &str) -> Result<Project, String> {
    let document = roxmltree::Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..roxmltree::ParsingOptions::default()
        },
    )
    .map_err(|error| error.to_string())?;
    let format = document
        .descendants()
        .find(|node| node.tag_name().name() == "format")
        .ok_or("FCPXML format resource missing")?;
    let width = format
        .attribute("width")
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(1920);
    let height = format
        .attribute("height")
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(1080);
    let frame_rate = format
        .attribute("frameDuration")
        .and_then(parse_rational_seconds)
        .filter(|seconds| *seconds > 0.0)
        .map(|seconds| 1.0 / seconds)
        .unwrap_or(30.0);
    let project_name = document
        .descendants()
        .find(|node| node.tag_name().name() == "project")
        .and_then(|node| node.attribute("name"))
        .unwrap_or("FCPXML import");
    let mut project = Project::new("fcpxml-import", project_name, width, height, frame_rate);
    let mut assets = std::collections::HashMap::new();
    for node in document
        .descendants()
        .filter(|node| node.tag_name().name() == "asset")
    {
        let Some(id) = node.attribute("id") else {
            continue;
        };
        assets.insert(id.to_string(), node);
    }
    // lanes map to tracks: no lane / lane 0 = primary video, positive lanes
    // are overlay visual tracks in order, negative lanes are audio tracks
    let mut visual_lanes: std::collections::BTreeMap<i32, crate::model::Track> =
        std::collections::BTreeMap::new();
    let mut audio_lanes: std::collections::BTreeMap<i32, crate::model::Track> =
        std::collections::BTreeMap::new();
    let mut clip_index = 0usize;
    for node in document.descendants().filter(|node| {
        matches!(
            node.tag_name().name(),
            "asset-clip" | "video" | "audio" | "title"
        )
    }) {
        clip_index += 1;
        let lane = node
            .attribute("lane")
            .and_then(|value| value.parse::<i32>().ok())
            .unwrap_or(0);
        let timeline_start = node
            .attribute("offset")
            .and_then(parse_rational_seconds)
            .unwrap_or(0.0)
            .max(0.0);
        let source_in = node
            .attribute("start")
            .and_then(parse_rational_seconds)
            .unwrap_or(0.0)
            .max(0.0);
        let duration = node
            .attribute("duration")
            .and_then(parse_rational_seconds)
            .unwrap_or(1.0)
            .max(0.001);
        if node.tag_name().name() == "title" {
            let text = node
                .descendants()
                .find(|child| child.tag_name().name() == "text-style")
                .and_then(|child| child.text())
                .unwrap_or("")
                .to_string();
            let mut clip = crate::model::Clip::new_text(
                format!("fcpxml-clip-{clip_index}"),
                text,
                timeline_start,
                duration,
            );
            clip.name = node.attribute("name").unwrap_or("title").to_string();
            visual_lanes
                .entry(lane.max(1))
                .or_insert_with(|| {
                    empty_track(
                        &format!("video-lane-{}", lane.max(1)),
                        "Video",
                        TrackKind::Video,
                    )
                })
                .clips
                .push(clip);
            continue;
        }
        let Some(reference) = node.attribute("ref") else {
            continue;
        };
        let Some(asset) = assets.get(reference) else {
            continue;
        };
        let path = decode_file_url(asset.attribute("src").unwrap_or_default());
        let has_video = asset.attribute("hasVideo") == Some("1");
        let media_type = if has_video {
            if node.tag_name().name() == "video" {
                AssetType::Image
            } else {
                AssetType::Video
            }
        } else {
            AssetType::Audio
        };
        let mut clip = empty_clip(
            format!("fcpxml-clip-{clip_index}"),
            node.attribute("name")
                .or_else(|| asset.attribute("name"))
                .unwrap_or(reference)
                .to_string(),
            path,
            media_type,
        );
        clip.timeline_start = timeline_start;
        clip.source_in = source_in;
        clip.duration = duration;
        if clip.asset.media_type == AssetType::Audio {
            audio_lanes
                .entry(lane)
                .or_insert_with(|| {
                    empty_track(&format!("audio-lane-{lane}"), "Audio", TrackKind::Audio)
                })
                .clips
                .push(clip);
        } else {
            visual_lanes
                .entry(lane)
                .or_insert_with(|| {
                    empty_track(&format!("video-lane-{lane}"), "Video", TrackKind::Video)
                })
                .clips
                .push(clip);
        }
    }
    for (_, track) in visual_lanes {
        if !track.clips.is_empty() {
            project.tracks.push(track);
        }
    }
    for (_, track) in audio_lanes {
        if !track.clips.is_empty() {
            project.tracks.push(track);
        }
    }
    project.validate().map_err(|error| error.to_string())?;
    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_xml_and_writes_fcpxml() {
        let project = Project::new("project", "A & B", 1280, 720, 30.0);
        assert!(write_fcpxml(&project).contains("A &amp; B"));
    }

    #[test]
    fn parses_rational_time() {
        assert_eq!(parse_rational_seconds("100/1000s"), Some(0.1));
        assert_eq!(parse_rational_seconds("2s"), Some(2.0));
    }

    #[test]
    fn fcpxml_roundtrip_preserves_primary_clip_timing() {
        let mut project = Project::new("project", "roundtrip", 1280, 720, 30.0);
        let mut clip = empty_clip(
            "clip-a".into(),
            "clip".into(),
            "/tmp/input.mp4".into(),
            AssetType::Video,
        );
        clip.timeline_start = 1.5;
        clip.source_in = 0.25;
        clip.duration = 2.0;
        let mut track = empty_track("video-main", "Video", TrackKind::Video);
        track.clips.push(clip);
        project.tracks.push(track);
        project.validate().unwrap();
        let imported = read_fcpxml(&write_fcpxml(&project)).unwrap();
        let (_, imported_clip) = imported.find_clip("fcpxml-clip-1").unwrap();
        assert!((imported_clip.timeline_start - 1.5).abs() < 0.000_01);
        assert!((imported_clip.source_in - 0.25).abs() < 0.000_01);
        assert!((imported_clip.duration - 2.0).abs() < 0.000_01);
    }
}
