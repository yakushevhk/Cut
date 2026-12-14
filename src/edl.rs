//! CMX3600-style EDL export.
//!
//! Serializes the primary track's edit decisions into the classic
//! flat-edit interchange format. EDL is inherently lossy (no effects,
//! no keyframes, no compositing — only cuts, sources and timecodes),
//! so this is an interop handoff for finishing workflows rather than a
//! project format.

use crate::model::{AssetType, Project, TrackKind};

fn edl_timecode(seconds: f64, frame_rate: f64) -> String {
    let fps = frame_rate.max(1.0).round() as u64;
    let total_frames = (seconds.max(0.0) * frame_rate.max(1.0)).round() as u64;
    let frames = total_frames % fps;
    let total_seconds = total_frames / fps;
    let hours = total_seconds / 3600;
    let minutes = (total_seconds / 60) % 60;
    let secs = total_seconds % 60;
    format!("{hours:02}:{minutes:02}:{secs:02}:{frames:02}")
}

/// Writes a simplified CMX3600-style EDL for interchange with finishing tools.
/// Effects, compositing and transitions are intentionally not represented by EDL.
/// CMX3600 EDL export: the lowest-common-denominator interchange of
/// classic editing — cuts and source reels only. Everything an EDL
/// cannot express (keyframes, effects, mixing) is dropped by design of
/// the format, and the writer documents the lossiness rather than
/// pretending at fidelity the destination cannot hold.
pub fn write_edl(project: &Project) -> String {
    let mut output = String::new();
    output.push_str(&format!("TITLE: {}\n", project.name));
    output.push_str("FCM: NON-DROP FRAME\n\n");
    let mut event = 1usize;
    for track in &project.tracks {
        let tape = match track.kind {
            TrackKind::Video => "V",
            TrackKind::Audio => "A",
            _ => continue,
        };
        for clip in track.ordered_clips() {
            if !matches!(clip.asset.media_type, AssetType::Video | AssetType::Audio) {
                continue;
            }
            output.push_str(&format!(
                "{event:03}  {:8} {tape}     C        {} {} {} {}\n",
                sanitize_reel(&clip.id),
                edl_timecode(clip.source_in, project.frame_rate),
                edl_timecode(clip.source_out(), project.frame_rate),
                edl_timecode(clip.timeline_start, project.frame_rate),
                edl_timecode(clip.end(), project.frame_rate)
            ));
            output.push_str(&format!("* FROM CLIP NAME: {}\n", clip.name));
            output.push_str(&format!("* SOURCE FILE: {}\n\n", clip.asset.path));
            event += 1;
        }
    }
    output
}

fn sanitize_reel(value: &str) -> String {
    let mut reel = value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .take(8)
        .collect::<String>();
    if reel.is_empty() {
        reel = "RUSTCUT".into();
    }
    reel
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AssetRef, Clip, Crop, Track, Transform};

    #[test]
    fn writes_cmx_style_events() {
        let mut project = Project::new("project", "demo", 1920, 1080, 30.0);
        project.tracks.push(Track {
            id: "video".into(),
            name: "video".into(),
            kind: TrackKind::Video,
            muted: false,
            visible: true,
            solo: false,
            locked: false,
            volume: 1.0,
            volume_keyframes: Vec::new(),
            ducking: 0.0,
            height: 42.0,
            clips: vec![Clip {
                id: "clip-a".into(),
                name: "Opening".into(),
                enabled: true,
                color: None,
                asset: AssetRef {
                    path: "opening.mp4".into(),
                    proxy_path: None,
                    media_type: AssetType::Video,
                },
                text_content: None,
                text_style: None,
                timeline_start: 0.0,
                duration: 2.0,
                source_in: 1.0,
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
        let edl = write_edl(&project);
        assert!(edl.contains("TITLE: demo"));
        assert!(edl.contains("001  clipa"));
        assert!(edl.contains("00:00:01:00 00:00:03:00 00:00:00:00 00:00:02:00"));
    }
}
