use crate::model::{AssetType, Project, TrackKind};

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
    let mut asset_ids = Vec::new();
    let mut spine = String::new();
    let mut asset_index = 2usize;
    if let Some(track) = project.primary_video_track() {
        for clip in track.ordered_clips() {
            if !matches!(clip.asset.media_type, AssetType::Video | AssetType::Image) {
                continue;
            }
            let asset_id = format!("r{asset_index}");
            asset_index += 1;
            asset_ids.push(asset_id.clone());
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
            spine.push_str(&format!(
                "        <{} ref=\"{}\" name=\"{}\" offset=\"{}\" start=\"{}\" duration=\"{}\"/>\n",
                element,
                asset_id,
                xml_escape(&clip.name),
                rational_seconds(clip.timeline_start),
                rational_seconds(clip.source_in),
                rational_seconds(clip.duration)
            ));
        }
    }
    for track in &project.tracks {
        if track.kind != TrackKind::Audio {
            continue;
        }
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
                "        <asset-clip ref=\"{}\" name=\"{}\" offset=\"{}\" start=\"{}\" duration=\"{}\" lane=\"1\"/>\n",
                asset_id,
                xml_escape(&clip.name),
                rational_seconds(clip.timeline_start),
                rational_seconds(clip.source_in),
                rational_seconds(clip.duration)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_xml_and_writes_fcpxml() {
        let project = Project::new("project", "A & B", 1280, 720, 30.0);
        assert!(write_fcpxml(&project).contains("A &amp; B"));
    }
}
