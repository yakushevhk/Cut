#![allow(clippy::field_reassign_with_default)]
use rustcut::model::{
    AssetRef, AssetType, Clip, Crop, Easing, Effect, EffectKind, Keyframe, KeyframeTrack, Marker,
    Mask, MaskKind, Project, Track, TrackKind, Transform, Transition, TransitionKind,
};
use rustcut::{Command, CommandEngine};

fn clip(id: &str, start: f64, duration: f64) -> Clip {
    Clip {
        id: id.into(),
        name: id.into(),
        enabled: true,
        color: None,
        asset: AssetRef {
            path: "input.mp4".into(),
            proxy_path: None,
            media_type: AssetType::Video,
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
        blend_mode: rustcut::model::BlendMode::Normal,
        transform: Transform::default(),
        opacity: 1.0,
        volume: 1.0,
        pan: 0.0,
        effects: vec![],
        keyframes: vec![],
        group_id: None,
    }
}

fn project() -> Project {
    let mut project = Project::new("project", "test", 1280, 720, 30.0);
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
        clips: vec![clip("a", 0.0, 2.0), clip("b", 3.0, 2.0)],
    });
    project.validate().unwrap();
    project
}

#[test]
fn export_animates_primary_clip_scale_keyframes() {
    let unique = format!("rustcut-scale-anim-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i",
            "testsrc=duration=1.0:size=64x64:rate=10",
            "-pix_fmt", "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("scale-anim", "scale-anim", 64, 64, 10.0);
    let mut c = clip("scaled", 0.0, 1.0);
    c.asset.path = media.to_string_lossy().into_owned();
    for property in ["transform.scale_x", "transform.scale_y"] {
        c.keyframes.push(KeyframeTrack {
            property: property.into(),
            points: vec![
                Keyframe { time: 0.0, value: 0.3, easing: Easing::Linear, bezier: None },
                Keyframe { time: 0.5, value: 1.0, easing: Easing::Linear, bezier: None },
            ],
        });
    }
    project.tracks.push(Track {
        id: "video-scale".into(),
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
        clips: vec![c],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project(&project, &output).unwrap();
    let bbox_area = |time: &str| -> usize {
        let frame = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner", "-loglevel", "error",
                "-ss", time, "-i", output.to_str().unwrap(),
                "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(frame.status.success());
        assert_eq!(frame.stdout.len(), 64 * 64);
        let mut min_x = 64usize;
        let mut max_x = 0usize;
        let mut min_y = 64usize;
        let mut max_y = 0usize;
        for y in 0..64usize {
            for x in 0..64usize {
                if frame.stdout[y * 64 + x] > 16 {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
        }
        if max_x <= min_x || max_y <= min_y {
            return 0;
        }
        (max_x - min_x) * (max_y - min_y)
    };
    let early = bbox_area("0.05");
    let late = bbox_area("0.8");
    assert!(
        late as f64 > early as f64 * 1.3,
        "primary scale animation should grow content: early={early} late={late}"
    );
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
}


#[test]
fn export_pads_transition_handles_in_source_frames() {
    // A 10fps source in a 30fps project: missing pre-handle padding is
    // inserted before fps conversion, so it must be counted in source
    // frames — otherwise frozen padding lasts several times too long and
    // the clip content appears stalled after the transition.
    let unique = format!("rustcut-handlefps-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i",
            "color=c=black:size=64x64:rate=10:duration=2,geq=lum='min(255,floor(N*12.75))':cb=128:cr=128",
            "-f", "lavfi", "-i", "sine=frequency=440:duration=2",
            "-pix_fmt", "yuv420p", "-shortest",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("handlefps", "handlefps", 64, 64, 30.0);
    let mut first = clip("first", 0.0, 1.0);
    first.asset.path = media.to_string_lossy().into_owned();
    first.transition_out = Some(rustcut::model::Transition {
        id: "tr".into(),
        kind: rustcut::model::TransitionKind::Dissolve,
        duration: 0.3,
        alignment: rustcut::model::TransitionAlignment::Center,
    });
    let mut second = clip("second", 1.0, 1.0);
    second.asset.path = media.to_string_lossy().into_owned();
    // source_in near the bright end so frames differ clearly from black
    second.source_in = 0.0;
    project.tracks.push(Track {
        id: "video-main".into(),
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
        clips: vec![first, second],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project(&project, &output).unwrap();
    let mean_luma = |time: &str| -> f64 {
        let frame = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner", "-loglevel", "error",
                "-ss", time, "-i", output.to_str().unwrap(),
                "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(frame.status.success());
        frame.stdout.iter().map(|v| *v as f64).sum::<f64>() / frame.stdout.len() as f64
    };
    // second clip local 0.45 (timeline 1.45): the gradient must be live by
    // then — with the bug it was still frozen near black.
    let lum = mean_luma("1.45");
    assert!(
        lum > 20.0,
        "gradient content should be playing shortly after the transition: lum={lum}"
    );
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
}

#[test]
fn validates_ordered_non_overlapping_timeline() {
    let project = project();
    project.validate().unwrap();
    assert_eq!(project.duration(), 5.0);
}

#[test]
fn empty_timeline_is_editable_but_not_exportable() {
    let project = Project::new("empty", "Empty", 1920, 1080, 30.0);
    assert!(project.validate_for_edit().is_ok());
    assert!(project.validate().is_err());
}

#[test]
fn rejects_overlap() {
    let mut project = project();
    project.tracks[0].clips[1].timeline_start = 1.5;
    assert!(project.validate().is_err());
}

#[test]
fn json_roundtrip_preserves_project() {
    let project = project();
    let encoded = serde_json::to_string(&project).unwrap();
    let decoded: Project = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, project);
}

#[test]
fn ripple_shift_after_moves_clips_and_markers() {
    let mut project = project();
    project.markers.push(Marker {
        id: "marker".into(),
        name: "marker".into(),
        time: 4.0,
        color: "#ffcc00".into(),
    });
    let mut engine = CommandEngine::new(project);
    engine
        .execute(Command::RippleShiftAfter {
            at: 3.0,
            delta: -1.0,
        })
        .unwrap();
    let project = engine.project();
    assert_eq!(project.tracks[0].clips[0].timeline_start, 0.0);
    assert_eq!(project.tracks[0].clips[1].timeline_start, 2.0);
    assert_eq!(project.markers[0].time, 3.0);
    assert!(engine.undo());
    assert_eq!(engine.project().tracks[0].clips[1].timeline_start, 3.0);
}

#[test]
fn split_trim_undo_redo_are_transactional() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::SplitClip {
            clip_id: "a".into(),
            at: 1.0,
            left_id: "a-left".into(),
            right_id: "a-right".into(),
        })
        .unwrap();
    assert_eq!(engine.project().tracks[0].clips.len(), 3);

    engine
        .execute(Command::TrimClip {
            clip_id: "a-right".into(),
            new_timeline_start: 1.25,
            new_end: 2.0,
        })
        .unwrap();
    let (_, trimmed) = engine.project().find_clip("a-right").unwrap();
    assert_eq!(trimmed.timeline_start, 1.25);
    assert_eq!(trimmed.duration, 0.75);
    assert_eq!(trimmed.source_in, 1.25);

    assert!(engine.undo());
    let (_, restored) = engine.project().find_clip("a-right").unwrap();
    assert_eq!(restored.timeline_start, 1.0);
    assert!(engine.redo());
    let (_, redone) = engine.project().find_clip("a-right").unwrap();
    assert_eq!(redone.timeline_start, 1.25);
}

#[test]
fn invalid_command_does_not_modify_project() {
    let mut engine = CommandEngine::new(project());
    let before = engine.project().clone();
    assert!(
        engine
            .execute(Command::MoveClip {
                clip_id: "b".into(),
                target_track_id: "video".into(),
                new_start: 1.0,
            })
            .is_err()
    );
    assert_eq!(engine.project(), &before);
    assert!(!engine.undo());
}

#[test]
fn opacity_and_volume_commands_validate_ranges() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::SetOpacity {
            clip_id: "a".into(),
            opacity: 0.4,
        })
        .unwrap();
    assert_eq!(engine.project().find_clip("a").unwrap().1.opacity, 0.4);
    assert!(
        engine
            .execute(Command::SetVolume {
                clip_id: "a".into(),
                volume: 11.0,
            })
            .is_err()
    );
}

#[test]
fn cover_time_command_validates_and_is_undoable() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::SetCoverTime {
            cover_time: Some(2.5),
        })
        .unwrap();
    assert_eq!(engine.project().cover_time, Some(2.5));
    assert!(engine.undo());
    assert_eq!(engine.project().cover_time, None);
    assert!(
        engine
            .execute(Command::SetCoverTime {
                cover_time: Some(-1.0),
            })
            .is_err()
    );
    assert!(
        engine
            .execute(Command::SetCoverTime {
                cover_time: Some(f64::NAN),
            })
            .is_err()
    );
}

#[test]
fn ripple_delete_shifts_following_clips() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::RippleDeleteClip {
            clip_id: "a".into(),
        })
        .unwrap();
    assert!(engine.project().find_clip("a").is_none());
    let (_, b) = engine.project().find_clip("b").unwrap();
    assert_eq!(b.timeline_start, 1.0);
    assert_eq!(engine.project().duration(), 3.0);
}

#[test]
fn slip_changes_source_without_moving_timeline() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::SlipClip {
            clip_id: "b".into(),
            source_delta: 0.75,
        })
        .unwrap();
    let (_, b) = engine.project().find_clip("b").unwrap();
    assert_eq!(b.timeline_start, 3.0);
    assert_eq!(b.source_in, 0.75);
}

#[test]
fn can_add_track_transactionally() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::AddTrack {
            track: Track {
                id: "text-new".into(),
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
                clips: vec![],
            },
            index: None,
        })
        .unwrap();
    assert_eq!(engine.project().tracks.len(), 2);
    assert!(engine.undo());
    assert_eq!(engine.project().tracks.len(), 1);
}

#[test]
fn move_track_reorders_z_stack_transactionally() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::AddTrack {
            track: Track {
                id: "overlay".into(),
                name: "Overlay".into(),
                kind: TrackKind::Video,
                muted: false,
                visible: true,
                solo: false,
                locked: false,
                volume: 1.0,
                volume_keyframes: Vec::new(),
                ducking: 0.0,
                height: 42.0,
                clips: vec![],
            },
            index: None,
        })
        .unwrap();
    assert_eq!(engine.project().tracks[1].id, "overlay");
    engine
        .execute(Command::MoveTrack {
            track_id: "overlay".into(),
            new_index: 0,
        })
        .unwrap();
    assert_eq!(engine.project().tracks[0].id, "overlay");
    assert!(engine.undo());
    assert_eq!(engine.project().tracks[1].id, "overlay");
}

#[test]
fn validates_keyframe_ranges() {
    let mut project = project();
    project.tracks[0].clips.clear();
    let mut c = clip("animated", 0.0, 2.0);
    c.keyframes.push(KeyframeTrack {
        property: "opacity".into(),
        points: vec![
            Keyframe {
                time: 0.0,
                value: 0.0,
                easing: Easing::Linear,
                bezier: None,
            },
            Keyframe {
                time: 2.0,
                value: 1.0,
                easing: Easing::EaseInOut,
                bezier: None,
            },
        ],
    });
    project.tracks[0].clips.push(c);
    assert!(project.validate().is_ok());

    let invalid = project.tracks[0].clips[0].clone();
    project.tracks[0].clips[0].keyframes[0].points[1].time = 3.0;
    assert!(project.validate().is_err());
    project.tracks[0].clips[0] = invalid;
    assert!(project.validate().is_ok());
}

#[test]
fn persistent_preview_stream_decodes_real_frames() {
    let unique = format!("rustcut-stream-test-{}", std::process::id());
    let media = std::env::temp_dir().join(unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=320x180:rate=30",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }

    let mut project = Project::new("stream-project", "stream", 320, 180, 30.0);
    let mut streaming_clip = clip("stream", 0.0, 1.0);
    streaming_clip.asset.path = media.to_string_lossy().into_owned();
    project.tracks.push(Track {
        id: "video-stream".into(),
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
        clips: vec![streaming_clip],
    });
    project.validate().unwrap();
    let stream = rustcut::render::start_primary_preview_stream(
        &project,
        0.2,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap()
    .expect("simple project should use persistent preview");
    let mut received = None;
    for _ in 0..200 {
        if let Ok(frame) = stream.try_recv() {
            received = Some(frame);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let (_, frame) = received.expect("preview stream should decode a frame");
    assert_eq!(frame.len(), 320 * 180 * 4);
    let _ = std::fs::remove_file(media);
}


#[test]
fn persistent_preview_stream_does_not_freeze_after_segment_skip() {
    // regression for the muxer pts-gap freeze: skipping segments shifts the
    // composited pts forward, and without the zero-basing the rawvideo muxer
    // filled the gap with clones of the first frame — every position then
    // mapped to the wrong content
    let media =
        std::env::temp_dir().join(format!("rustcut-skip-stream-{}.mp4", std::process::id()));
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=6:size=320x180:rate=30",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("skip-stream-project", "stream", 320, 180, 30.0);
    let mut first = clip("first", 0.0, 2.0);
    first.asset.path = media.to_string_lossy().into_owned();
    let mut second = clip("second", 2.0, 2.0);
    second.asset.path = media.to_string_lossy().into_owned();
    second.source_in = 2.0;
    let mut third = clip("third", 4.0, 2.0);
    third.asset.path = media.to_string_lossy().into_owned();
    third.source_in = 4.0;
    project.tracks.push(Track {
        id: "video-stream".into(),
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
        clips: vec![first, second, third],
    });
    project.validate().unwrap();
    // start past the first segment: the skip should engage and the stream
    // must not begin with a run of frozen frames
    let stream = rustcut::render::start_primary_preview_stream(
        &project,
        4.5,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap()
    .expect("skippable project should use persistent preview");
    assert!(
        stream.start_time > 0.5,
        "segment skipping should anchor the stream mid-timeline, got {}",
        stream.start_time
    );
    let mut frames = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
    while frames.len() < 30 && std::time::Instant::now() < deadline {
        match stream.try_recv() {
            Ok((index, bytes)) => frames.push((index, bytes)),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
        }
    }
    assert!(frames.len() >= 20, "expected a run of frames, got {}", frames.len());
    let pixels = 320 * 180;
    let diff = |a: &[u8], b: &[u8]| {
        let mut total = 0u64;
        let mut count = 0u64;
        for px in (0..pixels).step_by(11) {
            for ch in 0..3 {
                total += (a[px * 4 + ch] as i64 - b[px * 4 + ch] as i64).unsigned_abs();
                count += 1;
            }
        }
        total as f64 / count as f64
    };
    let mut frozen_pairs = 0u32;
    for pair in frames.windows(2).take(20) {
        if diff(&pair[0].1, &pair[1].1) < 0.3 {
            frozen_pairs += 1;
        }
    }
    assert!(
        frozen_pairs < 4,
        "stream head must not be frozen clones (pts gap-fill regression), got {frozen_pairs} frozen pairs"
    );
    let _ = std::fs::remove_file(media);
}

#[test]
fn persistent_preview_stream_supports_multiple_clips_and_gaps() {
    let media =
        std::env::temp_dir().join(format!("rustcut-multi-stream-{}.mp4", std::process::id()));
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=320x180:rate=30",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("multi-stream-project", "stream", 320, 180, 30.0);
    let mut first = clip("first", 0.0, 0.5);
    first.asset.path = media.to_string_lossy().into_owned();
    let mut second = clip("second", 1.0, 0.5);
    second.asset.path = media.to_string_lossy().into_owned();
    second.source_in = 0.5;
    project.tracks.push(Track {
        id: "video-stream".into(),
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
        clips: vec![first, second],
    });
    project.validate().unwrap();
    let stream = rustcut::render::start_primary_preview_stream(
        &project,
        0.75,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap()
    .expect("multi-clip primary timeline should use persistent preview");
    let mut received = None;
    for _ in 0..300 {
        if let Ok(frame) = stream.try_recv() {
            received = Some(frame);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(received.is_some(), "multi-clip stream should decode frames");
    let _ = std::fs::remove_file(media);
}

#[test]
fn persistent_preview_stream_supports_text_overlays() {
    let media =
        std::env::temp_dir().join(format!("rustcut-text-stream-{}.mp4", std::process::id()));
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=320x180:rate=30",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("text-stream-project", "stream", 320, 180, 30.0);
    let mut video = clip("video", 0.0, 1.0);
    video.asset.path = media.to_string_lossy().into_owned();
    project.tracks.push(Track {
        id: "video-stream".into(),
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
        clips: vec![video],
    });
    let mut text = clip("caption", 0.0, 1.0);
    text.asset.media_type = AssetType::Text;
    text.asset.path.clear();
    text.text_content = Some("STREAM TEXT".into());
    project.tracks.push(Track {
        id: "text-stream".into(),
        name: "text".into(),
        kind: TrackKind::Text,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![text],
    });
    project.validate().unwrap();
    let stream = rustcut::render::start_primary_preview_stream(
        &project,
        0.1,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap()
    .expect("text-composited timeline should use persistent preview");
    let mut received = None;
    for _ in 0..300 {
        if let Ok(frame) = stream.try_recv() {
            received = Some(frame);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        received.is_some(),
        "text-composited stream should decode frames"
    );
    let _ = std::fs::remove_file(media);
}

#[test]
fn persistent_preview_stream_supports_video_overlay_layers() {
    let media =
        std::env::temp_dir().join(format!("rustcut-layer-stream-{}.mp4", std::process::id()));
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=320x180:rate=30",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("layer-stream-project", "stream", 320, 180, 30.0);
    let mut video = clip("video", 0.0, 1.0);
    video.asset.path = media.to_string_lossy().into_owned();
    project.tracks.push(Track {
        id: "video-stream".into(),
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
        clips: vec![video],
    });
    let mut overlay = clip("overlay", 0.0, 1.0);
    overlay.asset.path = media.to_string_lossy().into_owned();
    overlay.transform.scale_x = 0.25;
    overlay.transform.scale_y = 0.25;
    overlay.blend_mode = rustcut::model::BlendMode::Screen;
    project.tracks.push(Track {
        id: "overlay-stream".into(),
        name: "overlay".into(),
        kind: TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![overlay],
    });
    project.validate().unwrap();
    let stream = rustcut::render::start_primary_preview_stream(
        &project,
        0.1,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap()
    .expect("multi-layer timeline should use persistent preview");
    let mut received = None;
    for _ in 0..300 {
        if let Ok(frame) = stream.try_recv() {
            received = Some(frame);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        received.is_some(),
        "multi-layer stream should decode frames"
    );
    let _ = std::fs::remove_file(media);
}

#[test]
fn persistent_preview_stream_supports_xfade_transitions() {
    let media = std::env::temp_dir().join(format!(
        "rustcut-transition-stream-{}.mp4",
        std::process::id()
    ));
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=320x180:rate=30",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("transition-stream-project", "stream", 320, 180, 30.0);
    let mut first = clip("first", 0.0, 0.6);
    first.asset.path = media.to_string_lossy().into_owned();
    first.transition_out = Some(Transition {
        id: "stream-transition".into(),
        kind: TransitionKind::Dissolve,
        duration: 0.2,
        alignment: rustcut::model::TransitionAlignment::Center,
    });
    let mut second = clip("second", 0.6, 0.6);
    second.asset.path = media.to_string_lossy().into_owned();
    second.source_in = 0.6;
    project.tracks.push(Track {
        id: "video-stream".into(),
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
        clips: vec![first, second],
    });
    project.validate().unwrap();
    let stream = rustcut::render::start_primary_preview_stream(
        &project,
        0.1,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap()
    .expect("transition timeline should use persistent preview");
    let mut received = None;
    for _ in 0..300 {
        if let Ok(frame) = stream.try_recv() {
            received = Some(frame);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(received.is_some(), "transition stream should decode frames");
    let _ = std::fs::remove_file(media);
}

#[test]
fn chained_transitions_preserve_timeline_duration() {
    let media = std::env::temp_dir().join(format!(
        "rustcut-transition-chain-{}.mp4",
        std::process::id()
    ));
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=3:size=320x180:rate=30",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("transition-chain-project", "chain", 320, 180, 30.0);
    let mut clips = Vec::new();
    for index in 0..3 {
        let mut item = clip(&format!("chain-{index}"), index as f64 * 0.6, 0.6);
        item.asset.path = media.to_string_lossy().into_owned();
        item.source_in = index as f64 * 0.6;
        if index < 2 {
            item.transition_out = Some(Transition {
                id: format!("chain-transition-{index}"),
                kind: TransitionKind::Dissolve,
                duration: 0.2,
                alignment: rustcut::model::TransitionAlignment::Center,
            });
        }
        clips.push(item);
    }
    project.tracks.push(Track {
        id: "video-chain".into(),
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
        clips,
    });
    project.validate().unwrap();
    let output = std::env::temp_dir().join(format!(
        "rustcut-transition-chain-output-{}.mp4",
        std::process::id()
    ));
    rustcut::render::export_project(&project, &output).unwrap();
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=duration",
            "-of",
            "csv=p=0",
            output.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let duration = String::from_utf8_lossy(&probe.stdout)
        .trim()
        .parse::<f64>()
        .unwrap();
    assert!(
        (duration - 1.8).abs() < 0.08,
        "chained transition duration {duration} should stay near 1.8"
    );
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
}

#[test]
fn export_scale_produces_smaller_output_dimensions() {
    let unique = format!("rustcut-scaled-export-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=320x180:rate=30",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("scaled-project", "scaled", 320, 180, 30.0);
    let mut scaled_clip = clip("scaled", 0.0, 1.0);
    scaled_clip.asset.path = media.to_string_lossy().into_owned();
    project.tracks.push(Track {
        id: "video-scaled".into(),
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
        clips: vec![scaled_clip],
    });
    project.validate().unwrap();
    let output = std::env::temp_dir()
        .join(&unique)
        .with_extension("scaled.mp4");
    let config = rustcut::render::ExportConfig {
        preview_scale: 0.5,
        ..rustcut::render::ExportConfig::default()
    };
    rustcut::render::export_project_with_config(&project, &output, &config).unwrap();
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0:s=x",
        ])
        .arg(&output)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "160x90");

    let upscaled = std::env::temp_dir()
        .join(&unique)
        .with_extension("upscaled.mp4");
    let config = rustcut::render::ExportConfig {
        preview_scale: 2.0,
        ..rustcut::render::ExportConfig::default()
    };
    rustcut::render::export_project_with_config(&project, &upscaled, &config).unwrap();
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0:s=x",
        ])
        .arg(&upscaled)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "640x360");

    let exact = std::env::temp_dir()
        .join(&unique)
        .with_extension("exact.mp4");
    let config = rustcut::render::ExportConfig {
        output_size: Some((200, 100)),
        ..rustcut::render::ExportConfig::default()
    };
    rustcut::render::export_project_with_config(&project, &exact, &config).unwrap();
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0:s=x",
        ])
        .arg(&exact)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "200x100");
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
    let _ = std::fs::remove_file(upscaled);
    let _ = std::fs::remove_file(exact);
}

#[test]
fn blur_fill_export_uses_media_as_padding() {
    let unique = format!("rustcut-blur-fill-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:size=90x160:duration=1:rate=30",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("blur-project", "blur", 160, 90, 30.0);
    let mut blur_clip = clip("blur", 0.0, 1.0);
    blur_clip.asset.path = media.to_string_lossy().into_owned();
    blur_clip.fit_mode = rustcut::model::FitMode::BlurFill;
    project.tracks.push(Track {
        id: "video-blur".into(),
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
        clips: vec![blur_clip],
    });
    project.validate().unwrap();
    let output = std::env::temp_dir().join(unique).with_extension("blur.mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let frame = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            output.to_str().unwrap(),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert_eq!(frame.stdout.len(), 160 * 90 * 3);
    let edge = (45 * 160 + 5) * 3;
    assert!(
        frame.stdout[edge] > 100,
        "edge red channel {} should be blurred media padding",
        frame.stdout[edge]
    );
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
}

#[test]
fn hdr_export_converts_color_metadata() {
    let unique = format!("rustcut-hdr-export-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=160x90:rate=30",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("hdr-project", "hdr", 160, 90, 30.0);
    let mut hdr_clip = clip("hdr", 0.0, 1.0);
    hdr_clip.asset.path = media.to_string_lossy().into_owned();
    project.tracks.push(Track {
        id: "video-hdr".into(),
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
        clips: vec![hdr_clip],
    });
    project.validate().unwrap();
    let output = std::env::temp_dir().join(unique).with_extension("hdr.mp4");
    let config = rustcut::render::ExportConfig {
        video_codec: "libx265".into(),
        pixel_format: "yuv420p10le".into(),
        color_space: "bt2020pq".into(),
        ..rustcut::render::ExportConfig::default()
    };
    rustcut::render::export_project_with_config(&project, &output, &config).unwrap();
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=pix_fmt,color_transfer,color_primaries,color_space",
            "-of",
            "csv=p=0",
        ])
        .arg(&output)
        .output()
        .unwrap();
    let metadata = String::from_utf8_lossy(&probe.stdout);
    assert!(metadata.contains("yuv420p10le"), "{metadata}");
    assert!(metadata.contains("smpte2084"), "{metadata}");
    assert!(metadata.contains("bt2020"), "{metadata}");
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
}

#[test]
fn brightness_amount_effect_changes_exported_video() {
    let unique = format!("rustcut-brightness-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=gray:size=64x64:rate=10:duration=0.4",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("brightness-project", "brightness", 64, 64, 10.0);
    let mut bright_clip = clip("bright", 0.0, 0.4);
    bright_clip.asset.path = media.to_string_lossy().into_owned();
    bright_clip.effects.push(Effect {
        id: "brightness".into(),
        kind: EffectKind::Brightness,
        enabled: true,
        params: serde_json::json!({"amount": 0.25}),
    });
    project.tracks.push(Track {
        id: "video-brightness".into(),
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
        clips: vec![bright_clip],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project(&project, &output).unwrap();
    let frame = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            "0.1",
            "-i",
            output.to_str().unwrap(),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(frame.status.success());
    assert_eq!(frame.stdout.len(), 64 * 64 * 3);
    let mean =
        frame.stdout.iter().map(|byte| *byte as f64).sum::<f64>() / frame.stdout.len() as f64;
    assert!(
        mean > 145.0,
        "brightness effect was not applied: mean {mean}"
    );
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
}

#[test]
fn gpu_export_writes_encoded_video() {
    let unique = format!("rustcut-gpu-export-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=0.5:size=160x90:rate=30",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("gpu-export-project", "gpu", 160, 90, 30.0);
    let mut gpu_clip = clip("gpu", 0.0, 0.5);
    gpu_clip.asset.path = media.to_string_lossy().into_owned();
    project.tracks.push(Track {
        id: "video-gpu".into(),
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
        clips: vec![gpu_clip],
    });
    if rustcut::gpu::render_project_gpu_preview(&project, 0.1, 1.0).is_err() {
        return;
    }
    let output = std::env::temp_dir().join(unique).with_extension("out.mp4");
    rustcut::render::export_project_gpu_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,width,height",
            "-of",
            "csv=p=0",
        ])
        .arg(&output)
        .output()
        .unwrap();
    let metadata = String::from_utf8_lossy(&probe.stdout);
    assert!(metadata.contains("h264"), "{metadata}");
    assert!(metadata.contains("160,90"), "{metadata}");
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
}

#[test]
fn hdr_input_tone_maps_to_bt709_output() {
    let unique = format!("rustcut-hdr-input-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=160x90:rate=30",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
            "-color_primaries",
            "bt2020",
            "-color_trc",
            "smpte2084",
            "-colorspace",
            "bt2020nc",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("hdr-input-project", "hdr-input", 160, 90, 30.0);
    let mut hdr_clip = clip("hdr-input", 0.0, 1.0);
    hdr_clip.asset.path = media.to_string_lossy().into_owned();
    project.tracks.push(Track {
        id: "video-hdr-input".into(),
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
        clips: vec![hdr_clip],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project(&project, &output).unwrap();
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=color_transfer,color_primaries,color_space",
            "-of",
            "csv=p=0",
        ])
        .arg(&output)
        .output()
        .unwrap();
    let metadata = String::from_utf8_lossy(&probe.stdout);
    assert!(metadata.contains("bt709"), "{metadata}");
    assert!(!metadata.contains("smpte2084"), "{metadata}");

    let hdr_output = std::env::temp_dir()
        .join(format!("{unique}-hdr"))
        .with_extension("mp4");
    let config = rustcut::render::ExportConfig {
        color_space: "bt2020pq".into(),
        ..Default::default()
    };
    rustcut::render::export_project_with_config(&project, &hdr_output, &config).unwrap();
    let hdr_probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=color_transfer,color_primaries,color_space",
            "-of",
            "csv=p=0",
        ])
        .arg(&hdr_output)
        .output()
        .unwrap();
    let hdr_metadata = String::from_utf8_lossy(&hdr_probe.stdout);
    assert!(hdr_metadata.contains("smpte2084"), "{hdr_metadata}");
    assert!(hdr_metadata.contains("bt2020"), "{hdr_metadata}");
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
    let _ = std::fs::remove_file(hdr_output);
}

#[test]
fn vertical_aspect_export_crops_output() {
    let unique = format!("rustcut-aspect-export-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=320x180:rate=30",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("aspect-project", "aspect", 320, 180, 30.0);
    let mut aspect_clip = clip("aspect", 0.0, 1.0);
    aspect_clip.asset.path = media.to_string_lossy().into_owned();
    project.tracks.push(Track {
        id: "video-aspect".into(),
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
        clips: vec![aspect_clip],
    });
    project.validate().unwrap();
    let output = std::env::temp_dir()
        .join(unique)
        .with_extension("vertical.mp4");
    let config = rustcut::render::ExportConfig {
        output_aspect: Some((9, 16)),
        ..rustcut::render::ExportConfig::default()
    };
    rustcut::render::export_project_with_config(&project, &output, &config).unwrap();
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0:s=x",
        ])
        .arg(&output)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "100x180");
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
}

#[test]
fn animated_polygon_mask_points_export() {
    let unique = format!("rustcut-animated-mask-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=320x180:rate=30",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("mask-project", "mask", 320, 180, 30.0);
    let mut masked_clip = clip("masked", 0.0, 1.0);
    masked_clip.asset.path = media.to_string_lossy().into_owned();
    masked_clip.mask = Some(Mask {
        kind: MaskKind::Polygon,
        x: 0.2,
        y: 0.2,
        width: 0.6,
        height: 0.6,
        points: vec![[0.2, 0.2], [0.8, 0.3], [0.5, 0.8]],
        ..Mask::default()
    });
    let point = |time, value| Keyframe {
        time,
        value,
        easing: Easing::Linear,
        bezier: None,
    };
    masked_clip.keyframes = vec![
        KeyframeTrack {
            property: "mask.point.0.x".into(),
            points: vec![point(0.0, 0.2), point(1.0, 0.5)],
        },
        KeyframeTrack {
            property: "mask.point.0.y".into(),
            points: vec![point(0.0, 0.2), point(1.0, 0.4)],
        },
    ];
    project.tracks.push(Track {
        id: "video-mask".into(),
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
        clips: vec![masked_clip],
    });
    project.validate().unwrap();
    let output = std::env::temp_dir().join(unique).with_extension("out.mp4");
    rustcut::render::export_project(&project, &output).unwrap();
    assert!(output.exists());
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
}

#[test]
fn roll_edit_moves_shared_boundary_without_changing_span() {
    let mut project = project();
    project.tracks[0].clips[1].timeline_start = 2.0;
    project.tracks[0].clips[1].source_in = 3.0;
    let mut engine = CommandEngine::new(project);
    engine
        .execute(Command::RollEdit {
            clip_id: "a".into(),
            delta: 0.5,
        })
        .unwrap();
    let track = &engine.project().tracks[0];
    let left = track.clips.iter().find(|clip| clip.id == "a").unwrap();
    let right = track.clips.iter().find(|clip| clip.id == "b").unwrap();
    assert_eq!(left.end(), 2.5);
    assert_eq!(right.timeline_start, 2.5);
    assert_eq!(right.source_in, 3.5);
    assert_eq!(right.end(), 4.0);
    assert!(engine.undo());
    assert_eq!(
        engine.project().tracks[0]
            .clips
            .iter()
            .find(|clip| clip.id == "b")
            .unwrap()
            .timeline_start,
        2.0
    );
}

#[test]
fn slide_edit_moves_clip_inside_neighbors_without_changing_span() {
    let mut project = project();
    project.tracks[0].clips.clear();
    project.tracks[0].clips.push(clip("left", 0.0, 2.0));
    project.tracks[0].clips.push(clip("middle", 2.0, 2.0));
    let mut right = clip("right", 4.0, 2.0);
    right.source_in = 3.0;
    project.tracks[0].clips.push(right);
    let mut engine = CommandEngine::new(project);
    engine
        .execute(Command::SlideEdit {
            clip_id: "middle".into(),
            delta: 0.5,
        })
        .unwrap();
    let track = &engine.project().tracks[0];
    let left = track.clips.iter().find(|clip| clip.id == "left").unwrap();
    let middle = track.clips.iter().find(|clip| clip.id == "middle").unwrap();
    let right = track.clips.iter().find(|clip| clip.id == "right").unwrap();
    assert_eq!(left.end(), 2.5);
    assert_eq!(middle.timeline_start, 2.5);
    assert_eq!(middle.end(), 4.5);
    assert_eq!(right.timeline_start, 4.5);
    assert_eq!(right.source_in, 3.5);
    assert_eq!(right.end(), 6.0);
}

#[test]
fn markers_are_transactional_and_serialized() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::AddMarker {
            marker: Marker {
                id: "marker-1".into(),
                name: "Beat".into(),
                time: 1.25,
                color: "orange".into(),
            },
        })
        .unwrap();
    assert_eq!(engine.project().markers.len(), 1);
    let json = serde_json::to_string(engine.project()).unwrap();
    assert!(json.contains("Beat"));
    assert!(engine.undo());
    assert!(engine.project().markers.is_empty());
    assert!(engine.redo());
    assert_eq!(engine.project().markers[0].time, 1.25);
}

#[test]
fn validates_pan_range() {
    let mut project = project();
    project.tracks[0].clips[0].pan = 0.75;
    assert!(project.validate().is_ok());
    project.tracks[0].clips[0].pan = 1.5;
    assert!(project.validate().is_err());
}

#[test]
fn validates_mask_bounds() {
    let mut project = project();
    project.tracks[0].clips[0].mask = Some(Mask {
        kind: MaskKind::Ellipse,
        x: 0.25,
        y: 0.25,
        width: 0.5,
        height: 0.5,
        feather: 0.1,
        rotation_degrees: 0.0,
        points: Vec::new(),
        invert: false,
    });
    assert!(project.validate().is_ok());
    if let Some(mask) = &mut project.tracks[0].clips[0].mask {
        mask.width = 0.8;
    }
    assert!(project.validate().is_err());
}

#[test]
fn duplicate_places_copy_after_source_without_overlap() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::DuplicateClip {
            clip_id: "a".into(),
        })
        .unwrap();
    let project = engine.project();
    let track = &project.tracks[0];
    assert_eq!(track.clips.len(), 3);
    let copy = track.clips.iter().find(|clip| clip.id == "a-copy").unwrap();
    assert_eq!(copy.timeline_start, 5.0);
    project.validate().unwrap();
    assert!(engine.undo());
    assert_eq!(engine.project().tracks[0].clips.len(), 2);
}

#[test]
fn rate_stretch_speed_preserves_source_range() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::SetSpeedPreserveSource {
            clip_id: "a".into(),
            speed: 2.0,
        })
        .unwrap();
    let clip = &engine.project().tracks[0].clips[0];
    assert_eq!(clip.speed, 2.0);
    assert!((clip.source_duration() - 2.0).abs() < 0.000_001);
    assert!((clip.duration - 1.0).abs() < 0.000_001);
    assert!(engine.undo());
    assert_eq!(engine.project().tracks[0].clips[0].duration, 2.0);
}

#[test]
fn transition_alignment_controls_handle_distribution() {
    let mut transition = Transition {
        id: "aligned".into(),
        kind: TransitionKind::Dissolve,
        duration: 0.8,
        alignment: rustcut::model::TransitionAlignment::Center,
    };
    assert_eq!(transition.incoming_handle(), 0.4);
    assert_eq!(transition.outgoing_handle(), 0.4);
    assert_eq!(transition.offset_within_outgoing(2.0), 1.6);
    transition.alignment = rustcut::model::TransitionAlignment::Start;
    assert_eq!(transition.incoming_handle(), 0.0);
    assert_eq!(transition.outgoing_handle(), 0.8);
    assert_eq!(transition.offset_within_outgoing(2.0), 2.0);
    transition.alignment = rustcut::model::TransitionAlignment::End;
    assert_eq!(transition.incoming_handle(), 0.8);
    assert_eq!(transition.outgoing_handle(), 0.0);
    assert_eq!(transition.offset_within_outgoing(2.0), 1.2);
}

#[test]
fn validates_adjacent_transition_constraints() {
    let mut project = project();
    project.tracks[0].clips[1].timeline_start = 2.0;
    project.tracks[0].clips[0].transition_out = Some(Transition {
        id: "transition".into(),
        kind: TransitionKind::FadeBlack,
        duration: 0.5,
        alignment: rustcut::model::TransitionAlignment::Center,
    });
    project.validate().unwrap();

    project.tracks[0].clips[0]
        .transition_out
        .as_mut()
        .unwrap()
        .duration = 3.0;
    assert!(project.validate().is_err());

    project.tracks[0].clips[0]
        .transition_out
        .as_mut()
        .unwrap()
        .duration = 0.5;
    project.tracks[0].clips[1].timeline_start = 3.0;
    assert!(project.validate().is_err());
}

#[test]
fn project_graph_contains_transition_and_output_nodes() {
    let mut project = project();
    project.tracks[0].clips[1].timeline_start = 2.0;
    project.tracks[0].clips[0].transition_out = Some(Transition {
        id: "transition".into(),
        kind: TransitionKind::FadeBlack,
        duration: 0.5,
        alignment: rustcut::model::TransitionAlignment::Center,
    });
    let graph = rustcut::graph::build_project_graph(&project).unwrap();
    assert!(graph.len() >= 10);
    assert!(graph.evaluation_order().is_ok());
}

#[test]
fn close_gap_shifts_following_clips() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::CloseGap {
            track_id: "video".into(),
            at: 2.5,
        })
        .unwrap();
    let second = engine.project().find_clip("b").unwrap().1;
    assert!((second.timeline_start - 2.0).abs() < 0.000_001);
}

#[test]
fn freeze_frame_inserts_image_and_ripples_following_media() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::InsertFreezeFrame {
            clip_id: "a".into(),
            at: 1.0,
            duration: 2.0,
            image_path: "freeze.png".into(),
            freeze_id: "freeze".into(),
            left_id: "a-left".into(),
            right_id: "a-right".into(),
        })
        .unwrap();
    let freeze = engine.project().find_clip("freeze").unwrap().1;
    assert_eq!(freeze.timeline_start, 1.0);
    assert_eq!(freeze.duration, 2.0);
    assert_eq!(freeze.asset.media_type, AssetType::Image);
    let right = engine.project().find_clip("a-right").unwrap().1;
    assert_eq!(right.timeline_start, 3.0);
    let following = engine.project().find_clip("b").unwrap().1;
    assert_eq!(following.timeline_start, 5.0);
}

#[test]
fn reverse_split_keeps_correct_source_window() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::SetReverse {
            clip_id: "a".into(),
            reverse: true,
        })
        .unwrap();
    let before = engine.project().find_clip("a").unwrap().1.clone();
    engine
        .execute(Command::SplitClip {
            clip_id: "a".into(),
            at: 1.0,
            left_id: "a-left".into(),
            right_id: "a-right".into(),
        })
        .unwrap();
    let right = engine.project().find_clip("a-right").unwrap().1;
    assert_eq!(right.source_in, before.source_in);
    assert!((right.source_out() - before.source_out() + 1.0).abs() < 0.000_001);
}

#[test]
fn ripple_insert_splits_and_shifts_timeline() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::RippleInsertTime {
            at: 1.0,
            duration: 2.0,
        })
        .unwrap();
    let left = engine.project().find_clip("a-ripple-left").unwrap().1;
    assert_eq!(left.end(), 1.0);
    let right = engine.project().find_clip("a-ripple-right").unwrap().1;
    assert_eq!(right.timeline_start, 3.0);
    let following = engine.project().find_clip("b").unwrap().1;
    assert_eq!(following.timeline_start, 5.0);
}

#[test]
fn continuous_inspector_edits_coalesce_into_one_undo_step() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::SetOpacity {
            clip_id: "a".into(),
            opacity: 0.8,
        })
        .unwrap();
    engine
        .execute(Command::SetOpacity {
            clip_id: "a".into(),
            opacity: 0.4,
        })
        .unwrap();
    assert_eq!(engine.project().find_clip("a").unwrap().1.opacity, 0.4);
    assert!(engine.undo());
    assert_eq!(engine.project().find_clip("a").unwrap().1.opacity, 1.0);
    assert!(!engine.undo());
}

#[test]
fn overwrite_range_trims_covered_clip_sections() {
    let mut engine = CommandEngine::new(project());
    engine
        .execute(Command::OverwriteRange {
            track_id: "video".into(),
            start: 1.0,
            end: 4.0,
        })
        .unwrap();
    engine.project().validate().unwrap();
    let clips = &engine.project().tracks[0].clips;
    assert_eq!(clips.len(), 2);
    let left = engine.project().find_clip("a-overwrite-left").unwrap().1;
    assert_eq!(left.timeline_start, 0.0);
    assert_eq!(left.end(), 1.0);
    let right = engine.project().find_clip("b-overwrite-right").unwrap().1;
    assert_eq!(right.timeline_start, 4.0);
    assert_eq!(right.end(), 5.0);
    assert_eq!(right.source_in, 1.0);
}

#[test]
fn persistent_stream_outputs_composited_overlay_frames() {
    let directory =
        std::env::temp_dir().join(format!("rustcut-stream-test-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let video = directory.join("primary.mp4");
    let overlay = directory.join("overlay.png");
    let video_status = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x180:rate=30:duration=3",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&video)
        .status()
        .unwrap();
    assert!(video_status.success());
    let overlay_status = std::process::Command::new("ffmpeg")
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
        .arg(&overlay)
        .status()
        .unwrap();
    assert!(overlay_status.success());

    let mut project = Project::new("stream", "stream", 320, 180, 30.0);
    let mut primary = clip("primary", 0.0, 3.0);
    primary.asset.path = video.to_string_lossy().into_owned();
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
        clips: vec![primary],
    });
    let mut sticker = clip("sticker", 0.0, 3.0);
    sticker.asset.path = overlay.to_string_lossy().into_owned();
    sticker.asset.media_type = AssetType::Image;
    project.tracks.push(Track {
        id: "overlay".into(),
        name: "overlay".into(),
        kind: TrackKind::Sticker,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![sticker],
    });
    project.validate().unwrap();

    let stream = rustcut::render::start_primary_preview_stream(
        &project,
        0.5,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap()
    .expect("stream should start");
    let mut frame = None;
    for _ in 0..60 {
        if let Ok((_, bytes)) = stream.try_recv() {
            frame = Some(bytes);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let frame = frame.expect("stream should produce a frame");
    assert_eq!(frame.len(), 320 * 180 * 4);
    let center = (90 * 320 + 160) * 4;
    assert!(
        frame[center] > 180,
        "center pixel should contain red overlay"
    );
    assert!(frame[center + 1] < 100);
}

#[test]
fn groups_and_ungroups_clips_transactionally() {
    let project = project();
    let mut engine = CommandEngine::new(project);
    engine
        .execute(Command::SetClipGroup {
            clip_ids: vec!["a".into(), "b".into()],
            group_id: Some("group-1".into()),
        })
        .unwrap();
    assert_eq!(
        engine.project().tracks[0].clips[0].group_id.as_deref(),
        Some("group-1")
    );
    assert_eq!(
        engine.project().tracks[0].clips[1].group_id.as_deref(),
        Some("group-1")
    );
    engine
        .execute(Command::SetClipGroup {
            clip_ids: vec!["a".into()],
            group_id: None,
        })
        .unwrap();
    assert_eq!(engine.project().tracks[0].clips[0].group_id, None);
    assert_eq!(
        engine.project().tracks[0].clips[1].group_id.as_deref(),
        Some("group-1")
    );
}

#[test]
fn prores_export_uses_final_codec_after_composite_pass() {
    let directory =
        std::env::temp_dir().join(format!("rustcut-prores-test-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let video = directory.join("primary.mp4");
    let overlay = directory.join("overlay.png");
    let video_status = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x90:rate=30:duration=0.5",
        ])
        .arg(&video)
        .status()
        .unwrap();
    assert!(video_status.success());
    let overlay_status = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=32x32",
            "-frames:v",
            "1",
        ])
        .arg(&overlay)
        .status()
        .unwrap();
    assert!(overlay_status.success());

    let mut project = Project::new("prores", "prores", 160, 90, 30.0);
    let mut primary = clip("primary", 0.0, 0.5);
    primary.asset.path = video.to_string_lossy().into_owned();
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
        clips: vec![primary],
    });
    let mut sticker = clip("sticker", 0.0, 0.5);
    sticker.asset.path = overlay.to_string_lossy().into_owned();
    sticker.asset.media_type = AssetType::Image;
    project.tracks.push(Track {
        id: "overlay".into(),
        name: "overlay".into(),
        kind: TrackKind::Sticker,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![sticker],
    });
    let output = directory.join("export.mov");
    let config = rustcut::render::ExportConfig {
        video_codec: "prores_ks".into(),
        pixel_format: "yuv422p10le".into(),
        audio_codec: "pcm_s16le".into(),
        ..rustcut::render::ExportConfig::default()
    };
    let report = rustcut::render::export_project_with_config(&project, &output, &config).unwrap();
    assert!(report.output.exists());
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "csv=p=0",
        ])
        .arg(&output)
        .output()
        .unwrap();
    assert!(probe.status.success());
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "prores");

    let alpha_output = directory.join("export-alpha.mov");
    let alpha_config = rustcut::render::ExportConfig {
        video_codec: "prores_ks".into(),
        pixel_format: "yuva444p10le".into(),
        audio_codec: "pcm_s16le".into(),
        ..rustcut::render::ExportConfig::default()
    };
    rustcut::render::export_project_with_config(&project, &alpha_output, &alpha_config).unwrap();
    let alpha_probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,pix_fmt",
            "-of",
            "csv=p=0",
        ])
        .arg(&alpha_output)
        .output()
        .unwrap();
    assert!(alpha_probe.status.success());
    assert_eq!(
        String::from_utf8_lossy(&alpha_probe.stdout).trim(),
        "prores,yuva444p12le"
    );

    let vp9_alpha_output = directory.join("export-alpha.webm");
    let vp9_alpha_config = rustcut::render::ExportConfig {
        video_codec: "libvpx-vp9".into(),
        pixel_format: "yuva420p".into(),
        audio_codec: "libopus".into(),
        ..rustcut::render::ExportConfig::default()
    };
    rustcut::render::export_project_with_config(&project, &vp9_alpha_output, &vp9_alpha_config)
        .unwrap();
    let vp9_probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,pix_fmt:stream_tags=alpha_mode",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(&vp9_alpha_output)
        .output()
        .unwrap();
    assert!(vp9_probe.status.success());
    let vp9_info = String::from_utf8_lossy(&vp9_probe.stdout);
    assert!(vp9_info.contains("codec_name=vp9"), "{vp9_info}");
    assert!(vp9_info.contains("TAG:alpha_mode=1"), "{vp9_info}");
}

#[test]
fn gif_export_writes_palette_animation() {
    let unique = format!("rustcut-gif-export-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=0.6:size=96x64:rate=10",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("gif-project", "gif", 96, 64, 10.0);
    let mut item = clip("gif", 0.0, 0.6);
    item.asset.path = media.to_string_lossy().into_owned();
    project.tracks.push(Track {
        id: "video-gif".into(),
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
        clips: vec![item],
    });
    project.validate().unwrap();
    let output = std::env::temp_dir().join(&unique).with_extension("gif");
    // Studio exports through the cancellable entry point regardless of
    // container; the GIF branch must still use the palette pipeline.
    let report = rustcut::render::export_project_with_config_cancelled(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        std::sync::Arc::new(rustcut::render::ExportProgress::default()),
    )
    .unwrap();
    assert_eq!(report.output, output);
    assert!(std::fs::metadata(&output).unwrap().len() > 1_000);
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "csv=p=0",
            output.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "gif");
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
}

#[test]
fn av1_export_uses_av1_codec() {
    let unique = format!("rustcut-av1-export-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=0.4:size=64x64:rate=5",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("av1-project", "av1", 64, 64, 5.0);
    let mut item = clip("av1", 0.0, 0.4);
    item.asset.path = media.to_string_lossy().into_owned();
    project.tracks.push(Track {
        id: "video-av1".into(),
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
        clips: vec![item],
    });
    project.validate().unwrap();
    let output = std::env::temp_dir().join(&unique).with_extension("webm");
    let config = rustcut::render::ExportConfig {
        video_codec: "libaom-av1".into(),
        pixel_format: "yuv420p".into(),
        crf: 35,
        audio_codec: "libopus".into(),
        audio_bitrate: "96k".into(),
        ..rustcut::render::ExportConfig::default()
    };
    rustcut::render::export_project_with_config(&project, &output, &config).unwrap();
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "csv=p=0",
            output.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "av1");
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
}

#[test]
fn two_pass_loudness_normalizes_master_export() {
    let unique = format!("rustcut-loudnorm-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x64:rate=10:duration=3",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=3",
            "-filter_complex",
            "[1:a]volume=0.05[a]",
            "-map",
            "0:v",
            "-map",
            "[a]",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(generated.status.success());
    let mut project = Project::new("loudness-project", "loudness", 64, 64, 10.0);
    let mut source = clip("loud", 0.0, 3.0);
    source.asset.path = media.to_string_lossy().into_owned();
    project.tracks.push(Track {
        id: "video-loudness".into(),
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
        clips: vec![source],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    let config = rustcut::render::ExportConfig {
        normalize_audio: true,
        ..rustcut::render::ExportConfig::default()
    };
    rustcut::render::export_project_with_config(&project, &output, &config).unwrap();
    let probe = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-i",
            output.to_str().unwrap(),
            "-af",
            "loudnorm=I=-16:TP=-1.5:LRA=11:print_format=json",
            "-f",
            "null",
            "-",
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&probe.stderr);
    let start = stderr.rfind('{').unwrap();
    let end = stderr.rfind('}').unwrap();
    let measured: serde_json::Value = serde_json::from_str(&stderr[start..=end]).unwrap();
    let input_i = measured["input_i"]
        .as_str()
        .unwrap()
        .parse::<f64>()
        .unwrap();
    assert!(
        (input_i + 16.0).abs() < 1.5,
        "input_i {input_i}, stderr {stderr}"
    );
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
}

#[test]
fn export_embeds_caption_track_subtitles() {
    let unique = format!("rustcut-softsubs-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x64:rate=10:duration=1",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(generated.status.success());
    let mut project = Project::new("subtitle-project", "subtitles", 64, 64, 10.0);
    let mut source = clip("source", 0.0, 1.0);
    source.asset.path = media.to_string_lossy().into_owned();
    project.tracks.push(Track {
        id: "video-subtitles".into(),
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
        clips: vec![source],
    });
    let mut caption = clip("caption", 0.0, 1.0);
    caption.asset.media_type = AssetType::Text;
    caption.asset.path = "caption".into();
    caption.text_content = Some("soft caption".into());
    project.tracks.push(Track {
        id: "captions".into(),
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
        clips: vec![caption],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    let config = rustcut::render::ExportConfig {
        embed_subtitles: true,
        ..rustcut::render::ExportConfig::default()
    };
    rustcut::render::export_project_with_config(&project, &output, &config).unwrap();
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "s:0",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "csv=p=0",
            output.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "mov_text");
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
}

#[test]
fn export_animates_audio_pan() {
    let unique = format!("rustcut-pan-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x64:rate=10:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-pix_fmt",
            "yuv420p",
            "-shortest",
            media.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(generated.status.success());
    let mut project = Project::new("pan-project", "pan", 64, 64, 10.0);
    let mut source = clip("pan-source", 0.0, 2.0);
    source.asset.path = media.to_string_lossy().into_owned();
    source.keyframes = vec![KeyframeTrack {
        property: "pan".into(),
        points: vec![
            Keyframe {
                time: 0.0,
                value: -1.0,
                easing: Easing::Linear,
                bezier: None,
            },
            Keyframe {
                time: 2.0,
                value: 1.0,
                easing: Easing::Linear,
                bezier: None,
            },
        ],
    }];
    project.tracks.push(Track {
        id: "video-pan".into(),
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
        clips: vec![source],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let raw = std::env::temp_dir().join(&unique).with_extension("s16le");
    let decoded = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-i",
            output.to_str().unwrap(),
            "-vn",
            "-f",
            "s16le",
            "-acodec",
            "pcm_s16le",
            raw.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(decoded.status.success());
    let bytes = std::fs::read(&raw).unwrap();
    let samples: Vec<i16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| i16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    let left: Vec<i64> = samples.iter().step_by(2).map(|v| i64::from(*v)).collect();
    let right: Vec<i64> = samples
        .iter()
        .skip(1)
        .step_by(2)
        .map(|v| i64::from(*v))
        .collect();
    let rate = 48_000usize;
    let rms = |channel: &[i64], start: usize, end: usize| {
        let slice = &channel[start.min(channel.len())..end.min(channel.len())];
        (slice.iter().map(|v| v * v).sum::<i64>() as f64 / slice.len().max(1) as f64).sqrt()
    };
    let frames = left.len();
    let end = (frames).min(2 * rate);
    let early_l = rms(&left, 0, (0.6 * rate as f64) as usize);
    let early_r = rms(&right, 0, (0.6 * rate as f64) as usize);
    let late_l = rms(&left, (1.4 * rate as f64) as usize, end);
    let late_r = rms(&right, (1.4 * rate as f64) as usize, end);
    assert!(
        early_l > early_r * 1.5,
        "early pan should favor left: {early_l} vs {early_r}"
    );
    assert!(
        late_r > late_l * 1.5,
        "late pan should favor right: {late_r} vs {late_l}"
    );
}

#[test]
fn export_burns_configured_watermark() {
    let unique = format!("rustcut-watermark-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=black:size=128x64:rate=10:duration=1",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(generated.status.success());
    let mut project = Project::new("watermark-project", "watermark", 128, 64, 10.0);
    let mut source = clip("watermark-source", 0.0, 1.0);
    source.asset.path = media.to_string_lossy().into_owned();
    project.tracks.push(Track {
        id: "video-watermark".into(),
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
        clips: vec![source],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig {
            watermark_text: Some("WM".into()),
            ..rustcut::render::ExportConfig::default()
        },
    )
    .unwrap();
    let frame = std::env::temp_dir().join(&unique).with_extension("raw");
    let decoded = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-i",
            output.to_str().unwrap(),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
            frame.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(decoded.status.success());
    let pixels = std::fs::read(&frame).unwrap();
    let lit = pixels.iter().filter(|value| **value > 80).count();
    assert!(
        lit > 20,
        "watermark text should draw bright pixels on black background, got {lit}"
    );
}

#[test]
fn export_supports_full_visual_effect_catalog() {
    let unique = format!("rustcut-effect-matrix-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x64:rate=10:duration=1",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(generated.status.success());
    let kinds = [
        EffectKind::Brightness,
        EffectKind::Contrast,
        EffectKind::Saturation,
        EffectKind::Gamma,
        EffectKind::Temperature,
        EffectKind::Tint,
        EffectKind::Blur,
        EffectKind::Sharpen,
        EffectKind::Grayscale,
        EffectKind::Sepia,
        EffectKind::Invert,
        EffectKind::HueRotate,
        EffectKind::Vignette,
        EffectKind::Noise,
        EffectKind::Pixelate,
        EffectKind::MotionBlur,
        EffectKind::VideoDenoise,
        EffectKind::Curves,
        EffectKind::ColorBalance,
        EffectKind::SelectiveColor,
        EffectKind::ChromaticAberration,
        EffectKind::Mirror,
        EffectKind::LensDistortion,
        EffectKind::SkinSmooth,
        EffectKind::Amplify,
        EffectKind::CameraShake,
        EffectKind::Emboss,
        EffectKind::Scanlines,
        EffectKind::Levels,
        EffectKind::LiftGammaGain,
        EffectKind::Dehaze,
        EffectKind::DropShadow,
        EffectKind::CornerRadius,
        EffectKind::Stroke,
        EffectKind::Vibrance,
        EffectKind::Deinterlace,
        EffectKind::Deflicker,
        EffectKind::Glitch,
        EffectKind::Vhs,
        EffectKind::OldFilm,
        EffectKind::EdgeDetect,
        EffectKind::Posterize,
        EffectKind::FadeIn,
        EffectKind::FadeOut,
    ];
    let mut project = Project::new("effect-matrix", "matrix", 64, 64, 10.0);
    let mut source = clip("effect-source", 0.0, 1.0);
    source.asset.path = media.to_string_lossy().into_owned();
    source.effects = kinds
        .iter()
        .enumerate()
        .map(|(index, kind)| Effect {
            id: format!("fx{index}"),
            kind: kind.clone(),
            enabled: true,
            params: serde_json::json!({}),
        })
        .collect();
    project.tracks.push(Track {
        id: "video-matrix".into(),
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
        clips: vec![source],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    assert!(output.exists());
}

#[test]
fn audio_mix_supports_full_audio_effect_catalog() {
    let unique = format!("rustcut-audiofx-matrix-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("wav");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            media.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(generated.status.success());
    let kinds = [
        EffectKind::Echo,
        EffectKind::Compressor,
        EffectKind::Bass,
        EffectKind::Treble,
        EffectKind::NoiseReduction,
        EffectKind::NoiseGate,
        EffectKind::Deesser,
        EffectKind::VoiceEnhance,
        EffectKind::PitchShift,
        EffectKind::Reverb,
        EffectKind::Chorus,
        EffectKind::Flanger,
        EffectKind::Tremolo,
        EffectKind::Vibrato,
        EffectKind::Distortion,
        EffectKind::ParametricEq,
        EffectKind::StereoWidth,
        EffectKind::ChannelMapping,
        EffectKind::VocalRemoval,
        EffectKind::VocalIsolation,
        EffectKind::AudioEcho,
        EffectKind::Bitcrusher,
        EffectKind::FadeIn,
        EffectKind::FadeOut,
    ];
    let mut project = Project::new("audiofx-matrix", "matrix", 64, 64, 10.0);
    let mut source = clip("audiofx-source", 0.0, 1.0);
    source.asset.path = media.to_string_lossy().into_owned();
    source.asset.media_type = AssetType::Audio;
    source.effects = kinds
        .iter()
        .enumerate()
        .map(|(index, kind)| Effect {
            id: format!("afx{index}"),
            kind: kind.clone(),
            enabled: true,
            params: serde_json::json!({}),
        })
        .collect();
    project.tracks.push(Track {
        id: "audio-matrix".into(),
        name: "audio".into(),
        kind: TrackKind::Audio,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![source],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.wav");
    rustcut::audio::export_audio_mix(&project, &output, "pcm_s16le", "0").unwrap();
    assert!(output.exists());
}

#[test]
fn export_chains_full_transition_catalog() {
    let unique = format!("rustcut-transition-matrix-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=32x32:rate=10:duration=20",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(generated.status.success());
    let kinds = [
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
    ];
    let mut project = Project::new("transition-matrix", "matrix", 32, 32, 10.0);
    let mut clips = Vec::new();
    let mut cursor = 0.0;
    for (index, kind) in kinds.iter().enumerate() {
        let mut clip = clip(&format!("tx{index}"), cursor, 0.4);
        clip.asset.path = media.to_string_lossy().into_owned();
        clip.source_in = (index as f64 * 0.3).min(18.0);
        clip.transition_out = Some(Transition {
            id: format!("txn{index}"),
            kind: *kind,
            duration: 0.2,
            alignment: rustcut::model::TransitionAlignment::Center,
        });
        cursor += 0.4;
        clips.push(clip);
    }
    clips.last_mut().unwrap().transition_out = None;
    project.tracks.push(Track {
        id: "video-transitions".into(),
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
        clips,
    });
    project.validate().unwrap();
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    assert!(output.exists());
}

#[test]
fn export_supports_simultaneous_keyframed_effects() {
    let unique = format!("rustcut-keyframe-matrix-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x64:rate=10:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-pix_fmt",
            "yuv420p",
            "-shortest",
            media.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(generated.status.success());
    let effects = [
        (EffectKind::Brightness, "brightness", "amount", 0.0, 0.4),
        (EffectKind::Contrast, "contrast", "amount", 0.8, 1.4),
        (EffectKind::Saturation, "saturation", "amount", 0.6, 1.5),
        (EffectKind::Gamma, "gamma", "amount", 0.8, 1.3),
        (EffectKind::HueRotate, "hue_rotate", "degrees", 0.0, 90.0),
        (EffectKind::Blur, "blur", "sigma", 0.2, 1.5),
        (
            EffectKind::Temperature,
            "temperature",
            "kelvin",
            4500.0,
            7500.0,
        ),
        (
            EffectKind::VideoDenoise,
            "video_denoise",
            "strength",
            1.0,
            6.0,
        ),
        (
            EffectKind::LensDistortion,
            "lens_distortion",
            "k1",
            0.0,
            0.3,
        ),
        (EffectKind::Amplify, "amplify", "factor", 1.0, 4.0),
        (EffectKind::ChromaKey, "chroma_key", "similarity", 0.1, 0.4),
        (EffectKind::Bass, "bass", "gain", 0.0, 6.0),
        (EffectKind::Compressor, "compressor", "ratio", 1.5, 4.0),
        (EffectKind::Distortion, "distortion", "drive", 0.2, 2.0),
        (EffectKind::ParametricEq, "parametric_eq", "gain", 0.0, -8.0),
    ];
    let mut project = Project::new("keyframe-matrix", "matrix", 64, 64, 10.0);
    let mut source = clip("keyframe-source", 0.0, 2.0);
    source.asset.path = media.to_string_lossy().into_owned();
    source.effects = effects
        .iter()
        .enumerate()
        .map(|(index, (kind, _, _, _, _))| Effect {
            id: format!("kf{index}"),
            kind: kind.clone(),
            enabled: true,
            params: serde_json::json!({}),
        })
        .collect();
    source.keyframes = effects
        .iter()
        .map(|(_, effect, parameter, start, end)| KeyframeTrack {
            property: format!("effect.{effect}.{parameter}"),
            points: vec![
                Keyframe {
                    time: 0.0,
                    value: *start,
                    easing: Easing::Linear,
                    bezier: None,
                },
                Keyframe {
                    time: 2.0,
                    value: *end,
                    easing: Easing::Linear,
                    bezier: None,
                },
            ],
        })
        .collect();
    project.tracks.push(Track {
        id: "video-keyframes".into(),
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
        clips: vec![source],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    assert!(output.exists());
    let gpu_output = std::env::temp_dir().join(&unique).with_extension("gpu.mp4");
    if rustcut::gpu::render_project_gpu_preview(&project, 0.5, 1.0).is_ok() {
        rustcut::render::export_project_gpu_with_config(
            &project,
            &gpu_output,
            &rustcut::render::ExportConfig::default(),
        )
        .unwrap();
        assert!(gpu_output.exists());
    }
}

fn matrix_project_with_media(media: &std::path::Path) -> Project {
    let mut project = Project::new("overlay-matrix", "matrix", 64, 64, 10.0);
    let mut base = clip("base", 0.0, 1.0);
    base.asset.path = media.to_string_lossy().into_owned();
    project.tracks.push(Track {
        id: "base-track".into(),
        name: "base".into(),
        kind: TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![base],
    });
    project
}

fn tiny_media(unique: &str) -> std::path::PathBuf {
    let media = std::env::temp_dir().join(unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x64:rate=10:duration=1",
            "-pix_fmt",
            "yuv420p",
            media.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(generated.status.success());
    media
}

#[test]
fn overlay_opacity_keyframes_evaluate_clip_local_time() {
    let unique = format!("rustcut-opacity-anim-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    // black base so brightness is purely overlay-driven
    let black = std::env::temp_dir().join(format!("{unique}-black")).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i", "color=c=black:size=64x64:rate=10:duration=1",
            "-pix_fmt", "yuv420p", black.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(generated.status.success());
    project.tracks[0].clips[0].asset.path = black.to_string_lossy().into_owned();
    // overlay starts at timeline 1.0 (mid-timeline) with clip-local opacity
    // keyframes 0->1 across its 1s duration. At timeline 1.5 (local 0.5)
    // opacity must be 0.5 — not the timeline-absolute value.
    let mut overlay = clip("opaoverlay", 1.0, 1.0);
    overlay.asset.path = media.to_string_lossy().into_owned();
    overlay.keyframes.push(KeyframeTrack {
        property: "opacity".into(),
        points: vec![
            Keyframe { time: 0.0, value: 0.0, easing: Easing::Linear, bezier: None },
            Keyframe { time: 1.0, value: 1.0, easing: Easing::Linear, bezier: None },
        ],
    });
    project.tracks.push(Track {
        id: "opacity-track".into(),
        name: "overlay".into(),
        kind: TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![overlay],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project(&project, &output).unwrap();
    let frame = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner", "-loglevel", "error",
            "-ss", "1.5", "-i", output.to_str().unwrap(),
            "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(frame.status.success());
    // base testsrc2 frame mean plus half-opacity overlay contribution — the
    // exact value depends on content, but timeline-absolute evaluation would
    // show opacity 1.0 while clip-local gives 0.5; compare against a static
    // opacity 1.0 render of the same project.
    let mut full = project.clone();
    full.tracks[1].clips[0].keyframes.clear();
    full.tracks[1].clips[0].opacity = 1.0;
    let full_output = std::env::temp_dir().join(format!("{unique}-full")).with_extension("mp4");
    rustcut::render::export_project(&full, &full_output).unwrap();
    let full_frame = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner", "-loglevel", "error",
            "-ss", "1.5", "-i", full_output.to_str().unwrap(),
            "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1",
        ])
        .output()
        .unwrap();
    let mean = frame.stdout.iter().map(|b| *b as f64).sum::<f64>() / frame.stdout.len() as f64;
    let full_mean =
        full_frame.stdout.iter().map(|b| *b as f64).sum::<f64>() / full_frame.stdout.len() as f64;
    let ratio = mean / full_mean.max(1.0);
    assert!(
        (ratio - 0.5).abs() < 0.18,
        "clip-local opacity at mid-fade should be half of full opacity: mean={mean} full={full_mean} ratio={ratio}"
    );
    let _ = std::fs::remove_file(output);
    let _ = std::fs::remove_file(full_output);
}

#[test]
fn export_supports_full_blend_mode_catalog() {
    let unique = format!("rustcut-blend-matrix-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    let modes = [
        rustcut::model::BlendMode::Add,
        rustcut::model::BlendMode::Multiply,
        rustcut::model::BlendMode::Screen,
        rustcut::model::BlendMode::Overlay,
        rustcut::model::BlendMode::Darken,
        rustcut::model::BlendMode::Lighten,
        rustcut::model::BlendMode::Difference,
        rustcut::model::BlendMode::Exclusion,
        rustcut::model::BlendMode::HardLight,
        rustcut::model::BlendMode::SoftLight,
        rustcut::model::BlendMode::Burn,
        rustcut::model::BlendMode::Dodge,
        rustcut::model::BlendMode::Subtract,
    ];
    for (index, mode) in modes.iter().enumerate() {
        let mut overlay = clip(&format!("blend{index}"), 0.0, 1.0);
        overlay.asset.path = media.to_string_lossy().into_owned();
        overlay.blend_mode = *mode;
        overlay.transform.scale_x = 0.5;
        overlay.transform.scale_y = 0.5;
        overlay.transform.x = (index as f64 - 6.0) * 3.0;
        project.tracks.push(Track {
            id: format!("blend-track{index}"),
            name: "overlay".into(),
            kind: TrackKind::Video,
            muted: false,
            visible: true,
            solo: false,
            locked: false,
            volume: 1.0,
            volume_keyframes: Vec::new(),
            ducking: 0.0,
            height: 42.0,
            clips: vec![overlay],
        });
    }
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    assert!(output.exists());
}

#[test]
fn export_supports_full_mask_catalog() {
    let unique = format!("rustcut-mask-matrix-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    let kinds = [
        MaskKind::Rectangle,
        MaskKind::Ellipse,
        MaskKind::Linear,
        MaskKind::Mirror,
        MaskKind::Rounded,
    ];
    for (index, kind) in kinds.iter().enumerate() {
        let mut overlay = clip(&format!("mask{index}"), 0.0, 1.0);
        overlay.asset.path = media.to_string_lossy().into_owned();
        overlay.transform.scale_x = 0.4;
        overlay.transform.scale_y = 0.4;
        overlay.transform.x = (index as f64 - 2.0) * 8.0;
        overlay.mask = Some(Mask {
            kind: *kind,
            x: 0.5,
            y: 0.5,
            width: 0.5,
            height: 0.5,
            feather: 0.05,
            rotation_degrees: 15.0,
            points: Vec::new(),
            invert: index % 2 == 0,
        });
        project.tracks.push(Track {
            id: format!("mask-track{index}"),
            name: "overlay".into(),
            kind: TrackKind::Video,
            muted: false,
            visible: true,
            solo: false,
            locked: false,
            volume: 1.0,
            volume_keyframes: Vec::new(),
            ducking: 0.0,
            height: 42.0,
            clips: vec![overlay],
        });
    }
    let mut polygon_overlay = clip("mask-polygon", 0.0, 1.0);
    polygon_overlay.asset.path = media.to_string_lossy().into_owned();
    polygon_overlay.transform.scale_x = 0.4;
    polygon_overlay.transform.scale_y = 0.4;
    polygon_overlay.mask = Some(Mask {
        kind: MaskKind::Polygon,
        x: 0.5,
        y: 0.5,
        width: 0.5,
        height: 0.5,
        feather: 0.02,
        rotation_degrees: 0.0,
        points: vec![[0.2, 0.2], [0.8, 0.3], [0.6, 0.8], [0.3, 0.7]],
        invert: false,
    });
    project.tracks.push(Track {
        id: "mask-track-polygon".into(),
        name: "overlay".into(),
        kind: TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![polygon_overlay],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    assert!(output.exists());
    let gpu_output = std::env::temp_dir().join(&unique).with_extension("gpu.mp4");
    if rustcut::gpu::render_project_gpu_preview(&project, 0.5, 1.0).is_ok() {
        rustcut::render::export_project_gpu_with_config(
            &project,
            &gpu_output,
            &rustcut::render::ExportConfig::default(),
        )
        .unwrap();
        assert!(gpu_output.exists());
    }
}

fn probe_duration(path: &std::path::Path) -> f64 {
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&probe.stdout)
        .trim()
        .parse()
        .unwrap()
}

#[test]
fn export_survives_randomized_project_shapes() {
    for seed in [11u64, 42, 1337] {
        let unique = format!("rustcut-fuzz-{seed}-{}", std::process::id());
        let media = tiny_media(&unique);
        let mut state = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let mut rand = move || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as f64 / (u32::MAX as f64)
        };
        let mut project = Project::new("fuzz", "fuzz", 64, 64, 10.0);
        let track_count = 2 + (rand() * 2.0) as usize;
        for track_index in 0..track_count {
            let mut clips = Vec::new();
            let mut cursor = 0.0;
            let clip_count = 1 + (rand() * 3.0) as usize;
            for clip_index in 0..clip_count {
                let duration = 0.3 + rand() * 0.9;
                let id = format!("t{track_index}c{clip_index}");
                let mut clip = clip(&id, cursor, duration);
                clip.asset.path = media.to_string_lossy().into_owned();
                clip.speed = 0.5 + rand() * 1.5;
                clip.volume = rand();
                clip.opacity = 0.3 + rand() * 0.7;
                clip.transform.x = (rand() - 0.5) * 20.0;
                clip.transform.y = (rand() - 0.5) * 20.0;
                clip.transform.scale_x = 0.4 + rand() * 0.6;
                clip.transform.scale_y = clip.transform.scale_x;
                clip.transform.rotation_degrees = (rand() - 0.5) * 60.0;
                if rand() < 0.5 {
                    clip.effects.push(Effect {
                        id: format!("fi{id}"),
                        kind: EffectKind::FadeIn,
                        enabled: true,
                        params: serde_json::json!({"duration": rand() * 0.2}),
                    });
                }
                if rand() < 0.5 {
                    clip.effects.push(Effect {
                        id: format!("fo{id}"),
                        kind: EffectKind::FadeOut,
                        enabled: true,
                        params: serde_json::json!({"duration": rand() * 0.2}),
                    });
                }
                if rand() < 0.6 {
                    clip.effects.push(Effect {
                        id: format!("e{id}"),
                        kind: if rand() < 0.5 {
                            EffectKind::Brightness
                        } else {
                            EffectKind::Contrast
                        },
                        enabled: true,
                        params: serde_json::json!({"amount": rand() * 0.4}),
                    });
                }
                cursor += duration;
                if rand() < 0.3 {
                    cursor += rand() * 0.4;
                }
                clips.push(clip);
            }
            project.tracks.push(Track {
                id: format!("fuzz-track{track_index}"),
                name: "fuzz".into(),
                kind: TrackKind::Video,
                muted: false,
                visible: true,
                solo: false,
                locked: false,
                volume: 1.0,
                volume_keyframes: Vec::new(),
                ducking: 0.0,
                height: 42.0,
                clips,
            });
        }
        let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
        rustcut::render::export_project_with_config(
            &project,
            &output,
            &rustcut::render::ExportConfig::default(),
        )
        .unwrap_or_else(|error| panic!("seed {seed} export failed: {error}"));
        let probed = probe_duration(&output);
        assert!(
            (probed - project.duration()).abs() < 0.6,
            "seed {seed} duration {} vs expected {}",
            probed,
            project.duration()
        );
    }
}

#[test]
fn export_optical_flow_interpolates_slow_motion() {
    let unique = format!("rustcut-optflow-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    let clip = &mut project.tracks[0].clips[0];
    clip.speed = 0.5;
    clip.duration = 1.0;
    clip.optical_flow = true;
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let duration = probe_duration(&output);
    assert!(
        (duration - 1.0).abs() < 0.35,
        "optical-flow export duration {duration}"
    );
    let frames = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(&output)
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .unwrap();
    let frame_size = 64 * 64 * 3;
    let data = &frames.stdout;
    let count = data.len() / frame_size;
    let distinct = (1..count)
        .filter(|index| {
            data[index * frame_size..(index + 1) * frame_size]
                != data[(index - 1) * frame_size..index * frame_size]
        })
        .count();
    assert!(
        distinct + 1 >= count * 3 / 4,
        "slow motion duplicated frames: {distinct} distinct of {count}"
    );
}

#[test]
fn export_optical_flow_preserves_transition_timeline() {
    let unique = format!("rustcut-optrans-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x64:rate=10:duration=4",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&media)
        .output()
        .unwrap();
    assert!(generated.status.success());
    let mut project = matrix_project_with_media(&media);
    let mut transition_counter = 0u32;
    let mut transition = || {
        transition_counter += 1;
        rustcut::model::Transition {
            id: format!("tr{transition_counter}"),
            kind: rustcut::model::TransitionKind::Dissolve,
            duration: 0.2,
            alignment: rustcut::model::TransitionAlignment::Center,
        }
    };
    let mut second = clip("second", 1.0, 1.0);
    second.asset.path = media.to_string_lossy().into_owned();
    second.speed = 0.5;
    second.optical_flow = true;
    second.source_in = 1.0;
    second.transition_out = Some(transition());
    let mut third = clip("third", 2.0, 1.0);
    third.asset.path = media.to_string_lossy().into_owned();
    third.source_in = 2.0;
    project.tracks[0].clips[0].transition_out = Some(transition());
    project.tracks[0].clips[0].duration = 1.0;
    project.tracks[0].clips.push(second);
    project.tracks[0].clips.push(third);
    let mut overlay = clip("overlay", 0.5, 1.5);
    overlay.asset.path = media.to_string_lossy().into_owned();
    overlay.transform.scale_x = 0.4;
    overlay.transform.scale_y = 0.4;
    project.tracks.push(Track {
        id: "overlay-track".into(),
        name: "overlay".into(),
        kind: TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![overlay],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let duration = probe_duration(&output);
    assert!(
        (duration - 3.0).abs() < 0.45,
        "transition timeline duration {duration}, expected 3.0"
    );
}

#[test]
fn export_image_clips_hold_full_duration() {
    let unique = format!("rustcut-image-{}", std::process::id());
    let image = std::env::temp_dir().join(&unique).with_extension("png");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x64:duration=0.1",
            "-frames:v",
            "1",
        ])
        .arg(&image)
        .output()
        .unwrap();
    assert!(generated.status.success());
    let mut project = matrix_project_with_media(&image);
    let clip = &mut project.tracks[0].clips[0];
    clip.asset.media_type = AssetType::Image;
    clip.duration = 1.5;
    clip.source_in = 0.0;
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let duration = probe_duration(&output);
    assert!(
        (duration - 1.5).abs() < 0.3,
        "image clip duration {duration}, expected 1.5"
    );
}

#[test]
fn export_text_only_project_renders_caption() {
    let unique = format!("rustcut-textonly-{}", std::process::id());
    let mut project = matrix_project_with_media(std::path::Path::new("/dev/null"));
    let clip = &mut project.tracks[0].clips[0];
    clip.asset.media_type = AssetType::Text;
    clip.asset.path = String::new();
    clip.text_content = Some("Title".into());
    clip.duration = 1.0;
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let duration = probe_duration(&output);
    assert!(
        (duration - 1.0).abs() < 0.3,
        "text-only duration {duration}, expected 1.0"
    );
}

#[test]
fn export_supports_relative_output_paths() {
    let unique = format!("rustcut-rel-{}", std::process::id());
    let media = tiny_media(&unique);
    let project = matrix_project_with_media(&media);
    let relative = format!("{unique}/out.mp4");
    std::fs::create_dir_all(&unique).unwrap();
    rustcut::render::export_project_with_config(
        &project,
        &relative,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    assert!(std::path::Path::new(&relative).exists());
    let _ = std::fs::remove_dir_all(&unique);
    let _ = std::fs::remove_dir_all(format!("{unique}/.rustcut-render-cache"));
}

#[test]
fn gpu_export_matches_cpu_timeline_duration() {
    let unique = format!("rustcut-gpuparity-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    let mut second = clip("second", 1.0, 1.0);
    second.asset.path = media.to_string_lossy().into_owned();
    project.tracks[0].clips[0].duration = 1.0;
    project.tracks[0].clips[0].transition_out = Some(rustcut::model::Transition {
        id: "tr".into(),
        kind: rustcut::model::TransitionKind::Dissolve,
        duration: 0.2,
        alignment: rustcut::model::TransitionAlignment::Center,
    });
    project.tracks[0].clips.push(second);
    if rustcut::gpu::render_project_gpu_preview(&project, 0.5, 1.0).is_err() {
        return;
    }
    let gpu_output = std::env::temp_dir().join(&unique).with_extension("gpu.mp4");
    rustcut::render::export_project_gpu_with_config(
        &project,
        &gpu_output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let gpu_duration = probe_duration(&gpu_output);
    assert!(
        (gpu_duration - 2.0).abs() < 0.45,
        "gpu export duration {gpu_duration}, expected 2.0"
    );
}

#[test]
fn gpu_export_color_effects_match_cpu_luminance() {
    let unique = format!("rustcut-gpucolor-{}", std::process::id());
    // Solid gray media: uniform frames make the CPU/GPU comparison immune to
    // frame-quantization noise that animated content (testsrc2) introduces
    // when the two paths decode slightly different frames at the same time.
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=gray:size=64x64:rate=30:d=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-shortest",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&media)
        .output()
        .unwrap();
    assert!(generated.status.success());
    let mut project = matrix_project_with_media(&media);
    project.tracks[0].clips[0].duration = 1.0;
    project.tracks[0].clips[0].effects = vec![rustcut::model::Effect {
        id: "fx".into(),
        kind: rustcut::model::EffectKind::Brightness,
        enabled: true,
        params: serde_json::json!({"brightness": -0.3}),
    }];
    if rustcut::gpu::render_project_gpu_preview(&project, 0.5, 1.0).is_err() {
        return;
    }
    let cpu_output = std::env::temp_dir()
        .join(format!("{unique}-cpu"))
        .with_extension("mp4");
    let gpu_output = std::env::temp_dir()
        .join(format!("{unique}-gpu"))
        .with_extension("mp4");
    rustcut::render::export_project_with_config(
        &project,
        &cpu_output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    rustcut::render::export_project_gpu_with_config(
        &project,
        &gpu_output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let mean_luma = |path: &std::path::Path| -> f64 {
        let frame = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner", "-loglevel", "error",
                "-ss", "0.5", "-i", path.to_str().unwrap(),
                "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(frame.status.success());
        frame.stdout.iter().map(|v| *v as f64).sum::<f64>() / frame.stdout.len() as f64
    };
    let cpu = mean_luma(&cpu_output);
    let gpu = mean_luma(&gpu_output);
    assert!(
        (cpu - gpu).abs() < 4.0,
        "gpu/cpu brightness effect mismatch: cpu {cpu}, gpu {gpu}"
    );
}

#[test]
fn split_clip_moves_outgoing_transition_to_right_half() {
    let unique = format!("rustcut-splittr-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    project.tracks[0].clips[0].duration = 1.0;
    let mut second = clip("second", 1.0, 1.0);
    second.asset.path = media.to_string_lossy().into_owned();
    project.tracks[0].clips[0].transition_out = Some(rustcut::model::Transition {
        id: "tr".into(),
        kind: rustcut::model::TransitionKind::Dissolve,
        duration: 0.2,
        alignment: rustcut::model::TransitionAlignment::Center,
    });
    project.tracks[0].clips.push(second);
    let mut engine = rustcut::commands::CommandEngine::new(project);
    engine
        .execute(rustcut::commands::Command::SplitClip {
            clip_id: "base".into(),
            at: 0.5,
            left_id: "main-left".into(),
            right_id: "main-right".into(),
        })
        .expect("split should validate");
    let clips = &engine.project().tracks[0].clips;
    let left = clips.iter().find(|clip| clip.id == "main-left").unwrap();
    let right = clips.iter().find(|clip| clip.id == "main-right").unwrap();
    assert!(left.transition_out.is_none());
    assert!(right.transition_out.is_some());
}

#[test]
fn split_clip_clamps_inherited_transition_to_right_half() {
    let unique = format!("rustcut-splittr-clamp-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    project.tracks[0].clips[0].duration = 1.0;
    let mut second = clip("second", 1.0, 1.0);
    second.asset.path = media.to_string_lossy().into_owned();
    project.tracks[0].clips[0].transition_out = Some(rustcut::model::Transition {
        id: "tr".into(),
        kind: rustcut::model::TransitionKind::Dissolve,
        duration: 0.8,
        alignment: rustcut::model::TransitionAlignment::Center,
    });
    project.tracks[0].clips.push(second);
    let mut engine = rustcut::commands::CommandEngine::new(project);
    engine
        .execute(rustcut::commands::Command::SplitClip {
            clip_id: "base".into(),
            at: 0.9,
            left_id: "main-left".into(),
            right_id: "main-right".into(),
        })
        .expect("near-end split should clamp the inherited transition");
    let right = engine
        .project()
        .tracks[0]
        .clips
        .iter()
        .find(|clip| clip.id == "main-right")
        .unwrap();
    let duration = right.transition_out.as_ref().unwrap().duration;
    assert!((duration - 0.1).abs() < 0.000_001);
    assert!(engine.undo());
    let restored = &engine.project().tracks[0].clips[0];
    assert_eq!(restored.transition_out.as_ref().unwrap().duration, 0.8);
}

#[test]
fn move_clip_breaking_adjacency_strips_transition_instead_of_failing() {
    let unique = format!("rustcut-movetr-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    project.tracks[0].clips[0].duration = 1.0;
    let mut second = clip("second", 1.0, 1.0);
    second.asset.path = media.to_string_lossy().into_owned();
    project.tracks[0].clips[0].transition_out = Some(rustcut::model::Transition {
        id: "tr".into(),
        kind: rustcut::model::TransitionKind::Dissolve,
        duration: 0.2,
        alignment: rustcut::model::TransitionAlignment::Center,
    });
    project.tracks[0].clips.push(second);
    let mut engine = rustcut::commands::CommandEngine::new(project);
    // Moving the second clip away opens a gap: the transition bridging the
    // cut can no longer exist, so the edit strips it rather than being
    // rejected outright (standard NLE semantics).
    engine
        .execute(rustcut::commands::Command::MoveClip {
            clip_id: "second".into(),
            target_track_id: "base-track".into(),
            new_start: 2.0,
        })
        .expect("move breaking adjacency should succeed by stripping the transition");
    let clips = &engine.project().tracks[0].clips;
    assert!(
        clips
            .iter()
            .all(|clip| clip.transition_out.is_none()),
        "broken transition should be stripped"
    );
    // Undo restores both the position and the transition.
    assert!(engine.undo());
    let restored = &engine.project().tracks[0].clips[0];
    assert!(restored.transition_out.is_some());
}

#[test]
fn trim_end_breaking_adjacency_strips_transition_instead_of_failing() {
    let unique = format!("rustcut-trimtr-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    project.tracks[0].clips[0].duration = 1.0;
    let mut second = clip("second", 1.0, 1.0);
    second.asset.path = media.to_string_lossy().into_owned();
    project.tracks[0].clips[0].transition_out = Some(rustcut::model::Transition {
        id: "tr".into(),
        kind: rustcut::model::TransitionKind::Dissolve,
        duration: 0.2,
        alignment: rustcut::model::TransitionAlignment::Center,
    });
    project.tracks[0].clips.push(second);
    let mut engine = rustcut::commands::CommandEngine::new(project);
    engine
        .execute(rustcut::commands::Command::TrimClip {
            clip_id: "base".into(),
            new_timeline_start: 0.0,
            new_end: 0.5,
        })
        .expect("trim breaking adjacency should succeed by stripping the transition");
    let clips = &engine.project().tracks[0].clips;
    assert!(clips[0].transition_out.is_none());
}

#[test]
fn duplicate_clip_rekeys_transition_ids() {
    let unique = format!("rustcut-duptr-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    project.tracks[0].clips[0].transition_out = Some(rustcut::model::Transition {
        id: "tr".into(),
        kind: rustcut::model::TransitionKind::Dissolve,
        duration: 0.2,
        alignment: rustcut::model::TransitionAlignment::Center,
    });
    let mut engine = rustcut::commands::CommandEngine::new(project);
    engine
        .execute(rustcut::commands::Command::DuplicateClip {
            clip_id: "base".into(),
        })
        .expect("duplicate should validate");
    let duplicate = engine.project().tracks[0]
        .clips
        .iter()
        .find(|clip| clip.id == "base-copy")
        .expect("duplicate exists");
    assert!(
        duplicate.transition_out.is_none(),
        "non-adjacent duplicate must drop the outgoing transition"
    );
}

#[test]
fn trim_and_split_keep_keyframes_in_range() {
    let unique = format!("rustcut-kftrim-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    project.tracks[0].clips[0].duration = 1.0;
    project.tracks[0].clips[0].keyframes.push(KeyframeTrack {
        property: "scale_x".into(),
        points: vec![
            Keyframe {
                time: 0.0,
                value: 1.0,
                easing: Easing::Linear,
                bezier: None,
            },
            Keyframe {
                time: 0.9,
                value: 2.0,
                easing: Easing::Linear,
                bezier: None,
            },
        ],
    });
    let mut engine = rustcut::commands::CommandEngine::new(project);
    engine
        .execute(rustcut::commands::Command::TrimClip {
            clip_id: "base".into(),
            new_timeline_start: 0.0,
            new_end: 0.5,
        })
        .expect("trim with out-of-range keyframes should still validate");
    let clip = &engine.project().tracks[0].clips[0];
    for track in &clip.keyframes {
        for point in &track.points {
            assert!(point.time <= clip.duration + 0.000_001);
        }
    }
}

#[test]
fn export_renders_nested_compound_clips() {
    let unique = format!("rustcut-compound-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut inner = matrix_project_with_media(&media);
    inner.name = "inner".into();
    let inner_path = std::env::temp_dir().join(format!("{unique}-inner.json"));
    inner.save_json(&inner_path).unwrap();
    let mut outer = matrix_project_with_media(&media);
    outer.tracks[0].clips[0].duration = 1.0;
    outer.tracks[0].clips[0].asset.media_type = AssetType::Compound;
    outer.tracks[0].clips[0].asset.path = inner_path.to_string_lossy().into_owned();
    let output = std::env::temp_dir().join(&unique).with_extension("mp4");
    rustcut::render::export_project_with_config(
        &outer,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .expect("compound export");
    let duration = probe_duration(&output);
    assert!(
        (duration - 1.0).abs() < 0.3,
        "compound export duration {duration}, expected 1.0"
    );
}

#[test]
fn export_renders_text_and_generated_clips_on_video_tracks() {
    let unique = format!("rustcut-contenttype-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    let mut text_clip = clip("ovtext", 0.0, 1.0);
    text_clip.asset.media_type = AssetType::Text;
    text_clip.asset.path = String::new();
    text_clip.text_content = Some("Overlay".into());
    let mut generated_clip = clip("ovgen", 0.0, 1.0);
    generated_clip.asset.media_type = AssetType::Generated;
    generated_clip.asset.path = String::new();
    generated_clip.timeline_start = 0.0;
    generated_clip.effects.push(rustcut::model::Effect {
        id: "fx".into(),
        kind: rustcut::model::EffectKind::Brightness,
        enabled: true,
        params: serde_json::json!({ "amount": 0.2 }),
    });
    let mut text_track = project.tracks[0].clone();
    text_track.id = "text-track".into();
    text_track.clips = vec![text_clip];
    let mut generated_track = project.tracks[0].clone();
    generated_track.id = "generated-track".into();
    generated_track.clips = vec![generated_clip];
    project.tracks.push(text_track);
    project.tracks.push(generated_track);
    let output = std::env::temp_dir().join(&unique).with_extension("mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .expect("export with content-typed overlay clips should succeed");
    let duration = probe_duration(&output);
    assert!(
        (duration - 1.0).abs() < 0.3,
        "export duration {duration}, expected 1.0"
    );
}

#[test]
fn export_concat_timeline_is_frame_exact_across_many_clips() {
    let unique = format!("rustcut-exact-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    project.frame_rate = 30.0;
    let template = project.tracks[0].clips[0].clone();
    project.tracks[0].clips.clear();
    for index in 0..10 {
        let mut clip = template.clone();
        clip.id = format!("exact-{index}");
        clip.timeline_start = index as f64 * 0.2;
        clip.duration = 0.2;
        clip.source_in = 0.0;
        project.tracks[0].clips.push(clip);
    }
    let output = std::env::temp_dir().join(&unique).with_extension("mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .expect("concat export");
    let duration = probe_duration(&output);
    assert!(
        (duration - 2.0).abs() < 0.05,
        "concat of ten 0.2s clips must total 2.0s, got {duration}"
    );
}

#[test]
fn export_supports_long_chained_transitions() {
    let unique = format!("rustcut-chain-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    let template = project.tracks[0].clips[0].clone();
    project.tracks[0].clips.clear();
    let kinds = [
        rustcut::model::TransitionKind::Dissolve,
        rustcut::model::TransitionKind::WipeLeft,
        rustcut::model::TransitionKind::SlideUp,
    ];
    for index in 0..8u32 {
        let mut clip = template.clone();
        clip.id = format!("chain-{index}");
        clip.timeline_start = index as f64 * 0.2;
        clip.duration = 0.2;
        clip.source_in = 0.0;
        if index < 7 {
            clip.transition_out = Some(rustcut::model::Transition {
                id: format!("chain-tr-{index}"),
                kind: kinds[index as usize % kinds.len()],
                duration: 0.1,
                alignment: rustcut::model::TransitionAlignment::Center,
            });
        }
        project.tracks[0].clips.push(clip);
    }
    let output = std::env::temp_dir().join(&unique).with_extension("mp4");
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .expect("chained transition export");
    let duration = probe_duration(&output);
    assert!(
        (duration - 1.6).abs() < 0.15,
        "eight 0.2s clips should total 1.6s, got {duration}"
    );
}

#[test]
fn ripple_insert_inside_transition_clip_validates() {
    let unique = format!("rustcut-ripins-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    project.tracks[0].clips[0].duration = 1.0;
    project.tracks[0].clips[0].transition_out = Some(rustcut::model::Transition {
        id: "tr".into(),
        kind: rustcut::model::TransitionKind::Dissolve,
        duration: 0.2,
        alignment: rustcut::model::TransitionAlignment::Center,
    });
    let mut second = clip("second", 1.0, 1.0);
    second.asset.path = media.to_string_lossy().into_owned();
    project.tracks[0].clips.push(second);
    let mut engine = rustcut::commands::CommandEngine::new(project);
    engine
        .execute(rustcut::commands::Command::RippleInsertTime {
            at: 0.5,
            duration: 0.5,
        })
        .expect("ripple insert inside a transition clip should validate");
}

#[test]
fn export_extends_frozen_base_and_overlay_past_primary_end() {
    let unique = format!("rustcut-overhang-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    project.tracks[0].clips[0].duration = 0.5;
    let mut overlay = clip("overhang", 0.0, 1.5);
    overlay.asset.path = media.to_string_lossy().into_owned();
    overlay.blend_mode = rustcut::model::BlendMode::Normal;
    overlay.transform.scale_x = 0.4;
    overlay.transform.scale_y = 0.4;
    project.tracks.push(Track {
        id: "overlay-track".into(),
        name: "overlay".into(),
        kind: TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![overlay],
    });
    let output =
        std::env::temp_dir().join(format!("rustcut-overhang-out-{}.mp4", std::process::id()));
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let duration = probe_duration(&output);
    assert!(
        (duration - 1.5).abs() < 0.1,
        "overlay past primary end must extend export to 1.5s, got {duration}"
    );
    // The compositor must keep working past the primary end: the base freezes
    // on its last frame and the overlay stays visible. Compare a late frame
    // against a frame before the primary end: both must show the overlay
    // compositing (non-uniform pixels), not a bare frozen or black frame.
    for at in ["0.3", "1.2"] {
        let frame =
            std::env::temp_dir().join(format!("rustcut-overhang-{at}-{}.png", std::process::id()));
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                at,
                "-i",
                output.to_str().unwrap(),
                "-frames:v",
                "1",
                "-y",
                frame.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(status.status.success());
        let pixels = std::process::Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("movie={},signalstats", frame.display()),
                "-show_entries",
                "frame_tags=lavfi.signalstats.YMAX",
                "-of",
                "csv=p=0",
                "-select_streams",
                "v",
            ])
            .output()
            .unwrap();
        let _ = pixels; // content check below via raw luma sampling instead
        let raw = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-i",
                frame.to_str().unwrap(),
                "-f",
                "rawvideo",
                "-pix_fmt",
                "gray",
                "-",
            ])
            .output()
            .unwrap();
        let distinct: std::collections::HashSet<u8> = raw.stdout.iter().copied().collect();
        assert!(
            distinct.len() > 2,
            "frame at {at}s should contain composited content, got {} distinct luma values",
            distinct.len()
        );
    }
}

#[test]
fn export_speed_ramp_is_frame_exact() {
    let unique = format!("rustcut-speedramp-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    project.tracks[0].clips[0].duration = 1.0;
    project.tracks[0].clips[0].keyframes.push(KeyframeTrack {
        property: "speed".into(),
        points: vec![
            Keyframe {
                time: 0.0,
                value: 0.5,
                easing: Easing::Linear,
                bezier: None,
            },
            Keyframe {
                time: 1.0,
                value: 1.0,
                easing: Easing::Linear,
                bezier: None,
            },
        ],
    });
    let output =
        std::env::temp_dir().join(format!("rustcut-speedramp-out-{}.mp4", std::process::id()));
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let duration = probe_duration(&output);
    assert!(
        (duration - 1.0).abs() < 0.08,
        "speed ramp export must stay exactly at the clip duration, got {duration}"
    );
}

#[test]
fn export_heart_and_diamond_masks_shape_geometry() {
    // both shapes must punch holes in the footage: diamond leaves content
    // only along the center cross (corners empty), heart leaves a pointed
    // bottom — asserting row-width profiles of the visible region
    for (kind, expect_top_narrow) in [
        (rustcut::model::MaskKind::Diamond, true),
        (rustcut::model::MaskKind::Heart, false),
    ] {
        let unique = format!("rustcut-maskshape-{}", std::process::id());
        let media = tiny_media(&unique);
        let mut project = matrix_project_with_media(&media);
        project.tracks[0].clips[0].mask = Some(rustcut::model::Mask {
            kind,
            x: 0.2,
            y: 0.2,
            width: 0.6,
            height: 0.6,
            feather: 0.0,
            rotation_degrees: 0.0,
            points: Vec::new(),
            invert: false,
        });
        let output = std::env::temp_dir()
            .join(format!("{unique}-out"))
            .with_extension("mp4");
        rustcut::render::export_project(&project, &output).unwrap();
        let frame = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner", "-loglevel", "error",
                "-ss", "0.5", "-i", output.to_str().unwrap(),
                "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(frame.status.success());
        assert_eq!(frame.stdout.len(), 64 * 64);
        // measure lit width on rows at 30%, 50%, 90% of frame height
        let width_at = |yfrac: f64| -> usize {
            let y = (64.0 * yfrac) as usize;
            (0..64usize).filter(|&x| frame.stdout[y * 64 + x] > 16).count()
        };
        let top = width_at(0.3);
        let mid = width_at(0.5);
        let bottom = width_at(0.9);
        if expect_top_narrow {
            // diamond: widest at middle, narrow at top and bottom
            assert!(
                mid > top && mid > bottom,
                "diamond should be widest at middle: top={top} mid={mid} bottom={bottom}"
            );
        } else {
            // heart: wide in the upper-middle lobe region, pointed tip at
            // the bottom — bottom row must be much narrower than mid
            assert!(
                mid > bottom + 3,
                "heart should taper to a point: mid={mid} bottom={bottom}"
            );
            assert!(bottom < 12, "heart tip should be narrow: bottom={bottom}");
        }
        let _ = std::fs::remove_file(media);
        let _ = std::fs::remove_file(output);
    }
}

#[test]
fn export_flip_horizontal_actually_mirrors() {
    // the primary transform graph used to apply hflip on top of the clip
    // filter chain that had already flipped — the two canceled and the
    // export was pixel-identical to the unflipped original
    let unique = format!("rustcut-flip-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i", "color=red:size=32x64:rate=10:duration=1",
            "-f", "lavfi", "-i", "color=blue:size=32x64:rate=10:duration=1",
            "-filter_complex", "[0][1]hstack",
            "-pix_fmt", "yuv420p",
        ])
        .arg(&media)
        .output()
        .unwrap();
    assert!(generated.status.success());
    let left_right = |flip: bool| -> (u16, u16) {
        let mut project = matrix_project_with_media(&media);
        project.tracks[0].clips[0].transform.flip_horizontal = flip;
        let output = std::env::temp_dir()
            .join(format!("{unique}-flipout-{flip}"))
            .with_extension("mp4");
        rustcut::render::export_project(&project, &output).unwrap();
        let frame = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner", "-loglevel", "error",
                "-ss", "0.5", "-i", output.to_str().unwrap(),
                "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(frame.status.success());
        let width = project.canvas.width as usize;
        let height = project.canvas.height as usize;
        assert_eq!(frame.stdout.len(), width * height * 3);
        let pixel = |x: usize| -> (u16, u16) {
            let offset = ((height / 2) * width + x) * 3;
            (
                frame.stdout[offset] as u16,
                frame.stdout[offset + 2] as u16,
            )
        };
        // sample inside the scaled centered content
        (pixel(width / 2 - width / 8).0, pixel(width / 2 + width / 8).1)
        // .0 = red channel of left sample, .2 = blue channel of right sample
    };
    let normal = left_right(false);
    let flipped = left_right(true);
    assert!(
        normal.0 > 150 && normal.1 > 150,
        "unflipped: left should be red, right blue — got {normal:?}"
    );
    assert!(
        flipped.0 < 100 && flipped.1 < 100,
        "flipped: left should now be blue (low red) and right red (low blue) — got {flipped:?}"
    );
    let _ = std::fs::remove_file(media);
}

#[test]
fn export_reverse_speed_ramp_does_not_deadlock() {
    // reverse ramps render the reversed intermediate cut to exactly the used
    // source window; the ramp integral can consume past that window, which
    // used to seek chunks past EOF — zero frames, concat deadlock. The fix
    // clamps reads to the probed media end so the export completes.
    let unique = format!("rustcut-revramp-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    project.tracks[0].clips[0].duration = 1.0;
    project.tracks[0].clips[0].reverse = true;
    project.tracks[0].clips[0].keyframes.push(KeyframeTrack {
        property: "speed".into(),
        points: vec![
            Keyframe {
                time: 0.0,
                value: 0.5,
                easing: Easing::Linear,
                bezier: None,
            },
            Keyframe {
                time: 1.0,
                value: 2.0,
                easing: Easing::Linear,
                bezier: None,
            },
        ],
    });
    let output =
        std::env::temp_dir().join(format!("rustcut-revramp-out-{}.mp4", std::process::id()));
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let duration = probe_duration(&output);
    assert!(
        (duration - 1.0).abs() < 0.08,
        "reverse speed ramp export must complete at the clip duration, got {duration}"
    );
}

#[test]
fn export_audio_only_project_renders_black_canvas_with_audio() {
    let unique = format!("rustcut-audioonly-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    let track = project.tracks.remove(0);
    project.tracks.push(Track {
        id: "audio-track".into(),
        name: "audio".into(),
        kind: TrackKind::Audio,
        clips: track.clips,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
    });
    let output =
        std::env::temp_dir().join(format!("rustcut-audioonly-out-{}.mp4", std::process::id()));
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let duration = probe_duration(&output);
    assert!(
        (duration - 1.0).abs() < 0.08,
        "audio-only export must match the audio clip duration, got {duration}"
    );
}

#[test]
fn export_applies_track_volume_and_mute() {
    let unique = format!("rustcut-trackvol-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    project.tracks[0].volume = 0.0;
    let output =
        std::env::temp_dir().join(format!("rustcut-trackvol-out-{}.mp4", std::process::id()));
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let mean = mean_volume_db(&output);
    assert!(
        mean < -60.0,
        "zero track volume must silence export audio, got {mean} dB"
    );
}

fn mean_volume_db(path: &std::path::Path) -> f64 {
    let result = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "info",
            "-i",
            path.to_str().unwrap(),
            "-af",
            "volumedetect",
            "-f",
            "null",
            "-",
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    stderr
        .split("mean_volume: ")
        .nth(1)
        .and_then(|tail| tail.split_whitespace().next())
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(0.0)
}

#[test]
fn export_loop_source_repeats_media_to_full_duration() {
    let unique = format!("rustcut-loop-{}", std::process::id());
    let media = tiny_media(&unique);
    let mut project = matrix_project_with_media(&media);
    project.tracks[0].clips[0].duration = 2.5;
    project.tracks[0].clips[0].loop_source = true;
    let output = std::env::temp_dir().join(format!("rustcut-loop-out-{}.mp4", std::process::id()));
    rustcut::render::export_project_with_config(
        &project,
        &output,
        &rustcut::render::ExportConfig::default(),
    )
    .unwrap();
    let duration = probe_duration(&output);
    assert!(
        (duration - 2.5).abs() < 0.08,
        "looped export must reach the full clip duration, got {duration}"
    );
}

#[test]
fn fcpxml_roundtrip_preserves_clip_positions() {
    let mut project = Project::new("rt", "rt", 1280, 720, 30.0);
    let mut first = clip("fcpx-a", 0.0, 1.5);
    first.source_in = 0.25;
    let second = clip("fcpx-b", 1.5, 2.0);
    project.tracks.push(Track {
        id: "video-main".into(),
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
        clips: vec![first, second],
    });
    let xml = rustcut::fcpxml::write_fcpxml(&project);
    let imported = rustcut::fcpxml::read_fcpxml(&xml).expect("fcpxml import");
    let clips: Vec<_> = imported
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter())
        .collect();
    assert_eq!(clips.len(), 2, "imported clips: {}", clips.len());
    assert!((clips[0].timeline_start - 0.0).abs() < 0.02);
    assert!((clips[0].duration - 1.5).abs() < 0.02);
    assert!((clips[1].timeline_start - 1.5).abs() < 0.02);
    assert!((clips[1].duration - 2.0).abs() < 0.02);
}

#[test]
fn otio_roundtrip_preserves_clip_positions() {
    let mut project = Project::new("rt", "rt", 1280, 720, 30.0);
    let first = clip("otio-a", 0.0, 1.5);
    let second = clip("otio-b", 1.5, 2.0);
    project.tracks.push(Track {
        id: "video-main".into(),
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
        clips: vec![first, second],
    });
    let json_text = rustcut::otio::write_otio(&project).expect("otio export");
    let imported = rustcut::otio::read_otio(&json_text).expect("otio import");
    let clips: Vec<_> = imported
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter())
        .collect();
    assert_eq!(clips.len(), 2, "imported clips: {}", clips.len());
    assert!((clips[0].duration - 1.5).abs() < 0.02);
    assert!((clips[1].timeline_start - 1.5).abs() < 0.02);
}

#[test]
fn webm_output_forces_vp9_and_opus() {
    use rustcut::render::ffmpeg::{compatible_audio_codec, compatible_video_codec};
    use std::path::Path;
    let video = compatible_video_codec(Path::new("out.webm"), "libx264");
    assert_eq!(video, "libvpx-vp9");
    assert_eq!(compatible_audio_codec(&video, "aac"), "libopus");
    // mp4 keeps the defaults untouched
    assert_eq!(
        compatible_video_codec(Path::new("out.mp4"), "libx264"),
        "libx264"
    );
}

#[test]
fn chroma_key_overlay_composites_with_true_transparency() {
    // regression: despill alpha=true left residual alpha on keyed pixels,
    // darkening the background instead of showing it through cleanly
    let unique = format!("rustcut-ck-{}", std::process::id());
    let dir = std::env::temp_dir().join(&unique);
    std::fs::create_dir_all(&dir).unwrap();
    let green = dir.join("green.mp4");
    let blue = dir.join("blue.mp4");
    for (path, graph) in [
        (&green, "color=green:size=160x120:duration=2,drawbox=x=50:y=40:w=40:h=40:c=red:t=fill"),
        (&blue, "color=blue:size=160x120:duration=2"),
    ] {
        let generated = std::process::Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-f", "lavfi", "-i", graph, "-pix_fmt", "yuv420p"])
            .arg(path)
            .output();
        let Ok(generated) = generated else { return };
        if !generated.status.success() {
            return;
        }
    }
    let mut project = Project::new("ck", "ck", 160, 120, 30.0);
    let mut bg = clip("bg", 0.0, 2.0);
    bg.asset.path = blue.to_str().unwrap().into();
    let mut fg = clip("fg", 0.0, 2.0);
    fg.asset.path = green.to_str().unwrap().into();
    fg.effects.push(Effect {
        id: "ck".into(),
        kind: EffectKind::ChromaKey,
        enabled: true,
        params: serde_json::json!({
            "color": "green",
            "similarity": 0.3,
            "blend": 0.1,
        }),
    });
    let mut main_track = Track {
        id: "main".into(),
        name: "main".into(),
        kind: TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![bg],
    };
    main_track.clips[0].duration = 2.0;
    let overlay_track = Track {
        id: "overlay".into(),
        name: "overlay".into(),
        kind: TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![fg],
    };
    project.tracks.push(main_track);
    project.tracks.push(overlay_track);

    let out = dir.join("out.mp4");
    rustcut::render::export_project(&project, &out).unwrap();
    let frame = dir.join("frame.png");
    let grabbed = std::process::Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-ss", "1", "-i"])
        .arg(&out)
        .args(["-frames:v", "1"])
        .arg(&frame)
        .output()
        .unwrap();
    assert!(grabbed.status.success());
    let bytes = std::fs::read(&frame).unwrap();
    let img = image::load_from_memory(&bytes).unwrap().to_rgb8();
    // keyed green area must show the underlying blue, not darkened blue
    let keyed = img.get_pixel(10, 10);
    assert!(
        keyed[2] > 200 && keyed[0] < 60,
        "keyed area should be blue, got {:?}",
        keyed
    );
    // red square survives the key
    let red = img.get_pixel(70, 60);
    assert!(red[0] > 180 && red[2] < 80, "square should be red, got {:?}", red);
}

#[test]
fn speed_ramp_accelerates_through_source() {
    // regression: sub-frame ramp chunks (shorter than one output frame)
    // were silently dropped by the concat, freezing ramped clips on their
    // first source second. colorsec source: red/green/blue/white per second.
    let unique = format!("rustcut-ramp-{}", std::process::id());
    let dir = std::env::temp_dir().join(&unique);
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("colorsec.mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-y", "-v", "error",
            "-f", "lavfi", "-i", "color=red:size=160x120:duration=1",
            "-f", "lavfi", "-i", "color=green:size=160x120:duration=1",
            "-f", "lavfi", "-i", "color=blue:size=160x120:duration=1",
            "-f", "lavfi", "-i", "color=white:size=160x120:duration=1",
            "-filter_complex", "[0][1][2][3]concat=n=4:v=1[out]",
            "-map", "[out]", "-pix_fmt", "yuv420p",
        ])
        .arg(&source)
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("ramp", "ramp", 160, 120, 30.0);
    let mut c = clip("vel", 0.0, 2.0);
    c.asset.path = source.to_str().unwrap().into();
    // linear speed ramp 1x -> 2x over the 2s clip: source(t) = t + 0.25t^2,
    // so export t=1.0 reads source 1.25 (green) and t=1.5 reads 2.06 (blue)
    c.keyframes.push(KeyframeTrack {
        property: "speed".into(),
        points: vec![
            Keyframe { time: 0.0, value: 1.0, easing: Easing::Linear, bezier: None },
            Keyframe { time: 2.0, value: 2.0, easing: Easing::Linear, bezier: None },
        ],
    });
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
        clips: vec![c],
    });
    let out = dir.join("out.mp4");
    rustcut::render::export_project(&project, &out).unwrap();
    let grab = |time: f64, name: &str| {
        let frame = dir.join(name);
        let ok = std::process::Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-ss", &format!("{time}"), "-i"])
            .arg(&out)
            .args(["-frames:v", "1"])
            .arg(&frame)
            .status()
            .unwrap();
        assert!(ok.success());
        let img = image::open(&frame).unwrap().to_rgb8();
        let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
        for pixel in img.pixels() {
            r += pixel[0] as u64;
            g += pixel[1] as u64;
            b += pixel[2] as u64;
        }
        let n = (img.width() * img.height()) as u64;
        (r / n, g / n, b / n)
    };
    let early = grab(0.5, "early.png");
    assert!(early.0 > 120 && early.1 < 90, "t=0.5 should be red, got {early:?}");
    let mid = grab(1.0, "mid.png");
    assert!(mid.1 > mid.0 && mid.1 > mid.2, "t=1.0 should be green, got {mid:?}");
    let late = grab(1.5, "late.png");
    assert!(late.2 > late.0 && late.2 > late.1, "t=1.5 should be blue, got {late:?}");
}

#[test]
fn export_audio_only_containers() {
    let project_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/showcase/showcase.project.json"
    );
    let project = rustcut::model::Project::load_json(project_path).expect("showcase loads");
    for (extension, codec) in [("wav", "pcm_s16le"), ("mp3", "mp3")] {
        let output = std::env::temp_dir().join(format!("rustcut-test-audioonly.{extension}"));
        rustcut::render::ffmpeg::export_project(&project, &output).expect("audio export succeeds");
        let probe = std::process::Command::new("ffprobe")
            .args([
                "-v", "error",
                "-show_entries", "stream=codec_name",
                "-of", "csv=p=0",
            ])
            .arg(&output)
            .output()
            .expect("ffprobe");
        let stdout = String::from_utf8_lossy(&probe.stdout);
        assert!(
            stdout.trim().starts_with(codec),
            "expected {codec} in {extension}, got {stdout}"
        );
        let duration_probe = std::process::Command::new("ffprobe")
            .args([
                "-v", "error",
                "-show_entries", "format=duration",
                "-of", "csv=p=0",
            ])
            .arg(&output)
            .output()
            .expect("ffprobe duration");
        let duration: f64 = String::from_utf8_lossy(&duration_probe.stdout)
            .trim()
            .parse()
            .expect("duration parses");
        assert!(
            (duration - 10.5).abs() < 0.1,
            "audio export duration {duration} ≈ 10.5"
        );
        let _ = std::fs::remove_file(&output);
    }
}

#[test]
fn export_speed_on_silent_source_is_frame_exact() {
    // silent video source (no audio stream): the synthesized silence track
    // must be padded/trimmed like real audio or -shortest truncates the
    // retimed video — this exported 3.0s instead of 4.0s before the fix
    let source = std::env::temp_dir().join("rustcut-silent-motion.mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-y", "-v", "error",
            "-f", "lavfi",
            "-i", "testsrc2=size=640x360:duration=4:rate=30",
            "-c:v", "libx264", "-pix_fmt", "yuv420p",
        ])
        .arg(&source)
        .output()
        .expect("generate silent source");
    assert!(generated.status.success());
    let mut project = rustcut::model::Project::new("t", "t", 1280, 720, 30.0);
    let mut clip = rustcut::model::Clip::new_media(
        "c1",
        source.to_string_lossy().into_owned(),
        rustcut::model::AssetType::Video,
        0.0,
        4.0,
    );
    clip.speed = 0.5;
    project.tracks.push(rustcut::model::Track {
        id: "v1".into(),
        name: "video".into(),
        kind: rustcut::model::TrackKind::Video,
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
    project.validate().expect("valid");
    let output = std::env::temp_dir().join("rustcut-silent-speed.mp4");
    rustcut::render::ffmpeg::export_project(&project, &output).expect("exports");
    let probe = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"])
        .arg(&output)
        .output()
        .expect("ffprobe");
    let duration: f64 = String::from_utf8_lossy(&probe.stdout)
        .trim()
        .parse()
        .expect("duration parses");
    assert!(
        (duration - 4.0).abs() < 0.1,
        "0.5x slow-motion on silent source must export 4.0s, got {duration}"
    );
    let _ = std::fs::remove_file(&output);
    let _ = std::fs::remove_file(&source);
}


#[test]
fn export_ducking_attenuates_music_under_voice() {
    // intermittent voice (silence, then a 300Hz burst) + constant 800Hz music
    // with ducking=0.8: the music band must drop audibly while voice plays
    let tmp = std::env::temp_dir();
    let voice = tmp.join("rustcut-duck-voice.wav");
    let music = tmp.join("rustcut-duck-music.wav");
    let gen_voice = std::process::Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-f", "lavfi", "-i"])
        .arg("sine=frequency=300:duration=1")
        .args(["-f", "lavfi", "-i", "anullsrc=r=48000:cl=mono", "-filter_complex"])
        .arg("[1]atrim=0:0.5[sil];[0:a]atrim=0:1[v];[sil][v]concat=n=2:v=0:a=1[p1];[p1]apad=pad_dur=1,atrim=0:3[out]")
        .args(["-map", "[out]"])
        .arg(&voice)
        .output()
        .expect("gen voice");
    assert!(gen_voice.status.success());
    let gen_music = std::process::Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-f", "lavfi", "-i"])
        .arg("sine=frequency=800:duration=4")
        .arg(&music)
        .output()
        .expect("gen music");
    assert!(gen_music.status.success());
    let mut project = rustcut::model::Project::new("t", "t", 640, 360, 30.0);
    let music_clip = rustcut::model::Clip::new_media(
        "music",
        music.to_string_lossy().into_owned(),
        rustcut::model::AssetType::Audio,
        0.0,
        3.5,
    );
    let voice_clip = rustcut::model::Clip::new_media(
        "voice",
        voice.to_string_lossy().into_owned(),
        rustcut::model::AssetType::Audio,
        0.0,
        3.0,
    );
    let mut music_track = rustcut::model::Track {
        id: "tm".into(),
        name: "music".into(),
        kind: rustcut::model::TrackKind::Audio,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.8,
        height: 42.0,
        clips: vec![music_clip],
    };
    let mut voice_track = music_track.clone();
    voice_track.id = "tv".into();
    voice_track.ducking = 0.0;
    voice_track.clips = vec![voice_clip];
    music_track.ducking = 0.8;
    project.tracks.push(music_track);
    project.tracks.push(voice_track);
    project.validate().expect("valid");
    let output = tmp.join("rustcut-duck-test.mp4");
    rustcut::render::ffmpeg::export_project(&project, &output).expect("exports");
    fn band_level(path: &std::path::Path, at: f64) -> f64 {
        let probe = std::process::Command::new("ffmpeg")
            .args(["-v", "info", "-ss"])
            .arg(format!("{at}"))
            .args(["-t", "0.3", "-i"])
            .arg(path)
            .args(["-map", "0:a", "-af", "highpass=f=700,lowpass=f=900,volumedetect", "-f", "null", "-"])
            .output()
            .expect("probe");
        let stderr = String::from_utf8_lossy(&probe.stderr);
        let line = stderr
            .lines()
            .rev()
            .find(|line| line.contains("mean_volume"))
            .unwrap_or("");
        line.split_whitespace()
            .nth(4)
            .and_then(|value| value.parse::<f64>().ok())
            .unwrap_or(-99.0)
    }
    // voice burst occupies 0.5-1.5s; compare music band inside the burst vs
    // the silent tail (compressor release 450ms, so measure well clear of it)
    let during_voice = band_level(&output, 0.9);
    let after_voice = band_level(&output, 2.6);
    assert!(
        during_voice < after_voice - 8.0,
        "music during voice {during_voice}dB should be ≥8dB below silent-tail level {after_voice}dB"
    );
    let _ = std::fs::remove_file(&output);
}

#[test]
fn overlay_dissolve_has_no_background_bleedthrough() {
    // red overlay dissolving into green over a blue base: at the midpoint the
    // blend must be red+green only — attenuating both sides of the crossfade
    // lets the base leak through
    let tmp = std::env::temp_dir();
    for (name, color, dur) in [("red", "red", "2"), ("green", "green", "2"), ("blue", "blue", "4")] {
        let path = tmp.join(format!("rustcut-xfade-{name}.mp4"));
        let generated = std::process::Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("color=c={color}:size=640x360:duration={dur}:rate=30"))
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
            .arg(&path)
            .output()
            .expect("gen");
        assert!(generated.status.success());
    }
    let mut project = rustcut::model::Project::new("t", "t", 1280, 720, 30.0);
    let base = rustcut::model::Clip::new_media(
        "base",
        tmp.join("rustcut-xfade-blue.mp4").to_string_lossy().into_owned(),
        rustcut::model::AssetType::Video,
        0.0,
        4.0,
    );
    let mut red = rustcut::model::Clip::new_media(
        "red",
        tmp.join("rustcut-xfade-red.mp4").to_string_lossy().into_owned(),
        rustcut::model::AssetType::Video,
        0.0,
        2.0,
    );
    red.transform.scale_x = 0.5;
    red.transform.scale_y = 0.5;
    red.transition_out = Some(rustcut::model::Transition {
        id: "tr".into(),
        kind: rustcut::model::TransitionKind::Dissolve,
        duration: 1.0,
        alignment: rustcut::model::TransitionAlignment::Center,
    });
    let mut green = red.clone();
    green.id = "green".into();
    green.asset.path = tmp.join("rustcut-xfade-green.mp4").to_string_lossy().into_owned();
    green.timeline_start = 2.0;
    green.transition_out = None;
    let mut base_track = rustcut::model::Track {
        id: "tb".into(),
        name: "base".into(),
        kind: rustcut::model::TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![base],
    };
    let mut over_track = base_track.clone();
    over_track.id = "to".into();
    over_track.clips = vec![red, green];
    base_track.clips = vec![rustcut::model::Clip::new_media(
        "base",
        tmp.join("rustcut-xfade-blue.mp4").to_string_lossy().into_owned(),
        rustcut::model::AssetType::Video,
        0.0,
        4.0,
    )];
    project.tracks.push(base_track);
    project.tracks.push(over_track);
    project.validate().expect("valid");
    let output = tmp.join("rustcut-xfade-test.mp4");
    rustcut::render::ffmpeg::export_project(&project, &output).expect("exports");
    // grab the center pixel at the dissolve midpoint (t=2.0)
    let frame = tmp.join("rustcut-xfade-mid.ppm");
    std::process::Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-ss", "2.0", "-i"])
        .arg(&output)
        .args(["-frames:v", "1"])
        .arg(&frame)
        .output()
        .expect("grab");
    let raw = std::fs::read(&frame).expect("frame");
    let data_start = raw
        .windows(2)
        .position(|window| window == b"\n2")
        .map(|_pos| {
            // locate pixel data after the third newline (P6 header)
            let mut seen = 0;
            let mut index = 0;
            for (i, byte) in raw.iter().enumerate() {
                if *byte == b'\n' {
                    seen += 1;
                    if seen == 3 {
                        index = i + 1;
                        break;
                    }
                }
            }
            index
        })
        .unwrap_or_else(|| {
            let mut seen = 0;
            let mut index = 0;
            for (i, byte) in raw.iter().enumerate() {
                if *byte == b'\n' {
                    seen += 1;
                    if seen == 3 {
                        index = i + 1;
                        break;
                    }
                }
            }
            index
        });
    let pixels = &raw[data_start..];
    let center = ((360 * 1280) + 640) * 3;
    let (r, g, b) = (pixels[center], pixels[center + 1], pixels[center + 2]);
    assert!(
        r > 90 && g > 40 && b < 30,
        "midpoint must be a red/green blend without blue bleed, got ({r},{g},{b})"
    );
    let _ = std::fs::remove_file(&output);
}

#[test]
fn primary_inline_text_renders_shadow_and_box() {
    // text clips inline on the primary storyline used the bare drawtext
    // variant: shadow/background/alignment silently dropped. lime shadow
    // inside the frame is unambiguous evidence the full style reached ffmpeg
    let mut project = rustcut::model::Project::new("t", "t", 1280, 720, 30.0);
    let mut text = rustcut::model::Clip::new_text("t1", "SHADOW", 0.0, 1.0);
    let mut style = rustcut::model::TextStyle::default();
    style.font_size = 120.0;
    style.shadow_x = 8.0;
    style.shadow_y = 8.0;
    style.shadow_color = "lime@1".into();
    text.text_style = Some(style);
    project.tracks.push(rustcut::model::Track {
        id: "tv".into(),
        name: "v".into(),
        kind: rustcut::model::TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![text],
    });
    project.validate().expect("valid");
    let output = std::env::temp_dir().join("rustcut-textshadow-test.mp4");
    rustcut::render::ffmpeg::export_project(&project, &output).expect("exports");
    let frame = std::env::temp_dir().join("rustcut-textshadow-test.ppm");
    let grabbed = std::process::Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-ss", "0.5", "-i"])
        .arg(&output)
        .args(["-frames:v", "1"])
        .arg(&frame)
        .output()
        .expect("grab");
    assert!(grabbed.status.success());
    let raw = std::fs::read(&frame).expect("frame");
    let mut parts = raw.splitn(4, |b| *b == b'\n');
    parts.next(); parts.next(); parts.next();
    let data = parts.next().expect("raster");
    let lime = data
        .as_chunks::<3>().0.iter()
        .filter(|px| px[1] > 150 && px[0] < 100 && px[2] < 100)
        .count();
    assert!(lime > 300, "lime shadow pixels {lime} — shadow dropped in inline primary text");
    let _ = std::fs::remove_file(&output);
    let _ = std::fs::remove_file(&frame);
}

#[test]
fn preview_renders_rotated_overlay_text() {
    // drawtext cannot rotate, so rotated text previously previewed upright
    // while export rotated it. The preview must match: 45° rotation turns the
    // wide text bbox into a square-ish one
    let mut project = rustcut::model::Project::new("t", "t", 1280, 720, 30.0);
    let mut text = rustcut::model::Clip::new_text("t1", "ROTATED", 0.0, 2.0);
    text.transform.rotation_degrees = 45.0;
    let mut style = rustcut::model::TextStyle::default();
    style.font_size = 100.0;
    text.text_style = Some(style);
    let mut track = rustcut::model::Track {
        id: "tv".into(),
        name: "v".into(),
        kind: rustcut::model::TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![rustcut::model::Clip::new_media(
            "base",
            "",
            rustcut::model::AssetType::Generated,
            0.0,
            2.0,
        )],
    };
    track.clips[0].color = Some("red".into());
    let mut text_track = track.clone();
    text_track.id = "tt".into();
    text_track.kind = rustcut::model::TrackKind::Text;
    text_track.clips = vec![text];
    project.tracks.push(track);
    project.tracks.push(text_track);
    let ppm = rustcut::render::render_preview_ppm(
        &project,
        1.0,
        &rustcut::render::ExportConfig::default(),
    )
    .expect("preview renders");
    // parse ppm raster
    let mut parts = ppm.splitn(4, |b| *b == b'\n');
    parts.next(); parts.next(); parts.next();
    let data = parts.next().expect("raster");
    let mut min_x = usize::MAX;
    let mut max_x = 0usize;
    let mut min_y = usize::MAX;
    let mut max_y = 0usize;
    let width = 1280usize;
    for (i, px) in data.as_chunks::<3>().0.iter().enumerate() {
        if px[0] > 200 && px[1] > 200 && px[2] > 200 {
            let x = i % width;
            let y = i / width;
            min_x = min_x.min(x); max_x = max_x.max(x);
            min_y = min_y.min(y); max_y = max_y.max(y);
        }
    }
    assert!(max_x > min_x && max_y > min_y, "no white text pixels found");
    let w = max_x - min_x;
    let h = max_y - min_y;
    let aspect = w as f64 / h.max(1) as f64;
    assert!(
        aspect < 2.5,
        "rotated text bbox {w}x{h} aspect {aspect:.2} — still upright in preview"
    );
}

#[test]
fn screen_blend_produces_correct_colors() {
    // ffmpeg's blend corrupts RGB when either side arrives in mismatched
    // format or with alpha: screen of red+green went purple. Both inputs
    // must be rgba with the fg alpha stripped (the alpha reconstruction
    // downstream discards those pixels anyway)
    let tmp = std::env::temp_dir();
    for (name, color) in [("red", "red"), ("green", "green")] {
        let path = tmp.join(format!("rustcut-blend-{name}.mp4"));
        let generated = std::process::Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("color=c={color}:size=640x360:duration=2:rate=30"))
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
            .arg(&path)
            .output()
            .expect("gen");
        assert!(generated.status.success());
    }
    let mut project = rustcut::model::Project::new("t", "t", 1280, 720, 30.0);
    let base = rustcut::model::Clip::new_media(
        "base",
        tmp.join("rustcut-blend-red.mp4").to_string_lossy().into_owned(),
        rustcut::model::AssetType::Video,
        0.0,
        2.0,
    );
    let mut over = rustcut::model::Clip::new_media(
        "over",
        tmp.join("rustcut-blend-green.mp4").to_string_lossy().into_owned(),
        rustcut::model::AssetType::Video,
        0.0,
        2.0,
    );
    over.transform.scale_x = 0.5;
    over.transform.scale_y = 0.5;
    over.blend_mode = rustcut::model::BlendMode::Screen;
    let mut base_track = rustcut::model::Track {
        id: "tb".into(),
        name: "base".into(),
        kind: rustcut::model::TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![base],
    };
    let mut over_track = base_track.clone();
    over_track.id = "to".into();
    over_track.clips = vec![over];
    base_track.clips[0].asset.path = tmp
        .join("rustcut-blend-red.mp4")
        .to_string_lossy()
        .into_owned();
    project.tracks.push(base_track);
    project.tracks.push(over_track);
    project.validate().expect("valid");
    let output = tmp.join("rustcut-blend-test.mp4");
    rustcut::render::ffmpeg::export_project(&project, &output).expect("exports");
    let frame = tmp.join("rustcut-blend-test.ppm");
    let grabbed = std::process::Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-ss", "1", "-i"])
        .arg(&output)
        .args(["-frames:v", "1"])
        .arg(&frame)
        .output()
        .expect("grab");
    assert!(grabbed.status.success());
    let raw = std::fs::read(&frame).expect("frame");
    let mut parts = raw.splitn(4, |b| *b == b'\n');
    let dims: Vec<usize> = std::str::from_utf8(parts.nth(1).unwrap_or(b"0 0"))
        .unwrap_or("0 0")
        .split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    parts.next();
    let data = parts.next().expect("raster");
    let (w, h) = (dims[0], dims[1]);
    let px = |x: usize, y: usize| {
        let i = (y * w + x) * 3;
        (data[i], data[i + 1], data[i + 2])
    };
    let (r, g, b) = px(w / 2, h / 2);
    assert!(
        r > 200 && (80..180).contains(&g) && b < 60,
        "screen(red,green) center ({r},{g},{b}) — expect yellow ~(252,120,0)"
    );
    let (r, g, b) = px(30, 30);
    assert!(
        r > 150 && g < 80 && b < 60,
        "corner ({r},{g},{b}) must stay base red — no overlay contamination"
    );
    let _ = std::fs::remove_file(&output);
    let _ = std::fs::remove_file(&frame);
}

#[test]
fn mirror_effect_produces_symmetric_output() {
    // the mirror effect must reflect one half of the frame onto the other —
    // a plain flip (the original bug) creates no symmetry at all
    let tmp = std::env::temp_dir();
    let src = tmp.join("rustcut-mirror-src.mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-f", "lavfi", "-i"])
        .arg("testsrc=size=640x360:duration=1:rate=30")
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
        .arg(&src)
        .output()
        .expect("gen");
    assert!(generated.status.success());
    let mut project = rustcut::model::Project::new("proj", "proj", 1280, 720, 30.0);
    let mut clip = rustcut::model::Clip::new_media(
        "mc",
        src.to_string_lossy().into_owned(),
        rustcut::model::AssetType::Video,
        0.0,
        1.0,
    );
    clip.effects.push(rustcut::model::Effect {
        id: "e".into(),
        kind: rustcut::model::EffectKind::Mirror,
        enabled: true,
        params: serde_json::json!({}),
    });
    project.tracks.push(rustcut::model::Track {
        id: "t".into(),
        name: "t".into(),
        kind: rustcut::model::TrackKind::Video,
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
    project.validate().expect("valid");
    let output = tmp.join("rustcut-mirror-test.mp4");
    rustcut::render::ffmpeg::export_project(&project, &output).expect("exports");
    let frame = tmp.join("rustcut-mirror-test.ppm");
    let grabbed = std::process::Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-ss", "0.5", "-i"])
        .arg(&output)
        .args(["-frames:v", "1"])
        .arg(&frame)
        .output()
        .expect("grab");
    assert!(grabbed.status.success());
    let raw = std::fs::read(&frame).expect("frame");
    let mut parts = raw.splitn(4, |b| *b == b'\n');
    let dims: Vec<usize> = std::str::from_utf8(parts.nth(1).unwrap_or(b"0 0"))
        .unwrap_or("0 0")
        .split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    parts.next();
    let data = parts.next().expect("raster");
    let (w, h) = (dims[0], dims[1]);
    // mean absolute difference between left half and mirrored right half
    let mut total = 0f64;
    let mut count = 0usize;
    for y in (0..h).step_by(20) {
        for x in 0..w / 2 {
            let i = (y * w + x) * 3;
            let j = (y * w + (w - 1 - x)) * 3;
            for c in 0..3 {
                total += (data[i + c] as f64 - data[j + c] as f64).abs();
                count += 1;
            }
        }
    }
    let diff = total / count.max(1) as f64;
    assert!(
        diff < 5.0,
        "mirrored frame must be symmetric about the vertical axis, mean diff {diff}"
    );
    let _ = std::fs::remove_file(&output);
    let _ = std::fs::remove_file(&frame);
}

#[test]
fn adjustment_layer_visual_effects_reach_export() {
    // adjustment layers silently dropped any effect outside the small
    // color-grading set — pixelate/glitch/mirror etc must composite too,
    // and the blend must tolerate effect chains that shift frame size or
    // pixel format
    let tmp = std::env::temp_dir();
    let src = tmp.join("rustcut-adj-src.mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-f", "lavfi", "-i"])
        .arg("testsrc=size=640x360:duration=1:rate=30")
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
        .arg(&src)
        .output()
        .expect("gen");
    assert!(generated.status.success());
    let mut project = rustcut::model::Project::new("proj", "proj", 1280, 720, 30.0);
    let clip = rustcut::model::Clip::new_media(
        "ac",
        src.to_string_lossy().into_owned(),
        rustcut::model::AssetType::Video,
        0.0,
        1.0,
    );
    let track = rustcut::model::Track {
        id: "t".into(),
        name: "t".into(),
        kind: rustcut::model::TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![clip],
    };
    let mut adj_clip = rustcut::model::Clip::new_media(
        "adj",
        String::new(),
        rustcut::model::AssetType::Generated,
        0.0,
        1.0,
    );
    adj_clip.effects.push(rustcut::model::Effect {
        id: "e".into(),
        kind: rustcut::model::EffectKind::Pixelate,
        enabled: true,
        params: serde_json::json!({"size": 24.0}),
    });
    let adj_track = rustcut::model::Track {
        id: "ta".into(),
        name: "ta".into(),
        kind: rustcut::model::TrackKind::Adjustment,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![adj_clip],
    };
    project.tracks.push(track);
    project.tracks.push(adj_track);
    project.validate().expect("valid");
    let output = tmp.join("rustcut-adj-test.mp4");
    rustcut::render::ffmpeg::export_project(&project, &output).expect("adjustment export must not crash");
    let meta = std::fs::metadata(&output).expect("output exists");
    assert!(meta.len() > 10_000, "export produced degenerate output");
    let frame = tmp.join("rustcut-adj-test.ppm");
    let grabbed = std::process::Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-ss", "0.5", "-i"])
        .arg(&output)
        .args(["-frames:v", "1"])
        .arg(&frame)
        .output()
        .expect("grab");
    assert!(grabbed.status.success());
    let raw = std::fs::read(&frame).expect("frame");
    let mut parts = raw.splitn(4, |b| *b == b'\n');
    let dims: Vec<usize> = std::str::from_utf8(parts.nth(1).unwrap_or(b"0 0"))
        .unwrap_or("0 0")
        .split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    parts.next();
    let data = parts.next().expect("raster");
    let (w, h) = (dims[0], dims[1]);
    // pixelation signature: long runs of horizontally identical pixels
    let y = h / 2;
    let mut runs = 0usize;
    let mut run_len = 1usize;
    for x in 1..w {
        let i = (y * w + x) * 3;
        let p = (y * w + x - 1) * 3;
        let same = (0..3).all(|c| (data[i + c] as i32 - data[p + c] as i32).abs() <= 4);
        if same {
            run_len += 1;
        } else {
            if run_len >= 8 {
                runs += 1;
            }
            run_len = 1;
        }
    }
    assert!(
        runs >= 5,
        "pixelated mid-row should have many long flat runs, found {runs}"
    );
    let _ = std::fs::remove_file(&output);
    let _ = std::fs::remove_file(&frame);
}

#[test]
fn export_stream_copy_passthrough() {
    let unique = format!("rustcut-streamcopy-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i",
            "testsrc=duration=4.0:size=64x64:rate=10",
            "-pix_fmt", "yuv420p", "-g", "5",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("streamcopy", "streamcopy", 64, 64, 10.0);
    let mut c = clip("solo", 0.0, 2.0);
    c.asset.path = media.to_string_lossy().into_owned();
    c.source_in = 1.0;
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
        clips: vec![c],
    });
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    let mut config = rustcut::render::ExportConfig::default();
    config.stream_copy = true;
    let started = std::time::Instant::now();
    rustcut::render::ffmpeg::export_project_with_config(&project, &output, &config).unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed.as_secs_f64() < 5.0,
        "passthrough must be near-instant, took {:.2}s",
        elapsed.as_secs_f64()
    );
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v", "error", "-show_entries", "format=duration",
            "-of", "csv=p=0", output.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let duration: f64 = String::from_utf8_lossy(&probe.stdout)
        .trim()
        .parse()
        .unwrap_or(0.0);
    assert!(
        (duration - 2.0).abs() < 0.75,
        "passthrough duration should track the trim (keyframe slack allowed), got {duration}"
    );
    // passthrough must NOT apply when the clip carries processing — same
    // project with an effect has to re-encode, which still succeeds
    let mut c2 = clip("solo", 0.0, 2.0);
    c2.asset.path = media.to_string_lossy().into_owned();
    c2.source_in = 1.0;
    c2.effects.push(Effect {
        id: "fx".into(),
        kind: EffectKind::Brightness,
        enabled: true,
        params: serde_json::json!({"amount": 0.2}),
    });
    let mut project2 = Project::new("streamcopy2", "streamcopy2", 64, 64, 10.0);
    project2.tracks.push(Track {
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
        clips: vec![c2],
    });
    let output2 = std::env::temp_dir().join(&unique).with_extension("out2.mp4");
    rustcut::render::ffmpeg::export_project_with_config(&project2, &output2, &config).unwrap();
    assert!(output2.exists());
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
    let _ = std::fs::remove_file(output2);
}

#[test]
fn export_lottie_overlay_composites_with_alpha() {
    let lottie = std::path::Path::new("examples/confetti.lottie.json");
    if !lottie.exists() {
        return;
    }
    let unique = format!("rustcut-lottie-{}", std::process::id());
    let media = std::env::temp_dir().join(&unique).with_extension("mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i",
            "testsrc=duration=2.0:size=160x90:rate=10",
            "-pix_fmt", "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut project = Project::new("lottie", "lottie", 160, 90, 10.0);
    let mut base = clip("base", 0.0, 2.0);
    base.asset.path = media.to_string_lossy().into_owned();
    let mut sticker = clip("sticker", 0.0, 2.0);
    sticker.asset.path = lottie.to_string_lossy().into_owned();
    sticker.asset.media_type = rustcut::model::AssetType::Lottie;
    for (id, clips) in [("v1", vec![base]), ("v2", vec![sticker])] {
        project.tracks.push(Track {
            id: id.into(),
            name: id.into(),
            kind: TrackKind::Video,
            muted: false,
            visible: true,
            solo: false,
            locked: false,
            volume: 1.0,
            volume_keyframes: Vec::new(),
            ducking: 0.0,
            height: 42.0,
            clips,
        });
    }
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project(&project, &output).unwrap();
    // two frames well apart must differ — proves the rasterized animation
    // actually progressed through the pipeline rather than freezing on one
    // frame or rendering nothing at all
    let grab = |time: &str, name: &str| {
        let frame = std::env::temp_dir().join(name);
        std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner", "-loglevel", "error", "-y",
                "-ss", time, "-i", output.to_str().unwrap(),
                "-frames:v", "1", frame.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        std::fs::read(&frame).unwrap()
    };
    let early = grab("0.2", "lt-a.png");
    let late = grab("1.6", "lt-b.png");
    assert_ne!(early, late, "lottie frames must differ over time");
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(output);
}

#[test]
fn export_masked_png_overlay_uses_input_sized_alpha_coverage() {
    let unique = format!("rustcut-masked-png-overlay-{}", std::process::id());
    let media = tiny_media(&unique);
    let overlay_path = std::env::temp_dir().join(&unique).with_extension("overlay.png");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:size=32x32",
            "-frames:v",
            "1",
            overlay_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(generated.status.success());
    let mut project = matrix_project_with_media(&media);
    let mut overlay = clip("png-overlay", 0.0, 1.0);
    overlay.asset.path = overlay_path.to_string_lossy().into_owned();
    overlay.asset.media_type = AssetType::Image;
    overlay.mask = Some(Mask {
        kind: MaskKind::Rectangle,
        x: 0.25,
        y: 0.25,
        width: 0.5,
        height: 0.5,
        ..Mask::default()
    });
    project.tracks.push(Track {
        id: "png-overlay-track".into(),
        name: "overlay".into(),
        kind: TrackKind::Video,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![overlay],
    });
    project.validate().unwrap();
    let output = std::env::temp_dir().join(&unique).with_extension("out.mp4");
    rustcut::render::export_project(&project, &output).unwrap();
    assert!(output.metadata().unwrap().len() > 1000);
    let decoded = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            output.to_str().unwrap(),
            "-f",
            "null",
            "-",
        ])
        .status()
        .unwrap();
    assert!(decoded.success());
    let _ = std::fs::remove_file(media);
    let _ = std::fs::remove_file(overlay_path);
    let _ = std::fs::remove_file(output);
}

#[test]
fn reframe_tracks_moving_subject() {
    let media = std::env::temp_dir().join(format!("rustcut-reframe-{}.mp4", std::process::id()));
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i",
            "color=black:size=320x180:rate=10:duration=4[d];color=white:size=20x20:rate=10:duration=4[w];[d][w]overlay=x='20+70*t':y=80",
            "-pix_fmt", "yuv420p",
            media.to_str().unwrap(),
        ])
        .output();
    let Ok(generated) = generated else { return };
    if !generated.status.success() {
        return;
    }
    let mut c = clip("moving", 0.0, 4.0);
    c.asset.path = media.to_string_lossy().into_owned();
    let centers = rustcut::reframe::analyze_motion_centers(&c, 10.0).unwrap();
    assert!(centers.len() > 10, "need dense center samples");
    // the dot sweeps left to right over 4 seconds — early centroid left of
    // center, late centroid right of center, monotonic-ish overall drift
    let early = centers[1].1;
    let late = centers[centers.len() - 1].1;
    assert!(
        late > early + 0.2,
        "centroid must follow the dot rightward: early={early:.3} late={late:.3}"
    );
    let tracks = rustcut::reframe::reframe_keyframes(&centers, 320, 180, 9.0 / 16.0).unwrap();
    assert_eq!(tracks.len(), 2);
    let left = &tracks[0];
    assert_eq!(left.property, "crop.left");
    let first = left.points.first().unwrap().value;
    let lastpt = left.points.last().unwrap().value;
    assert!(
        lastpt > first + 0.1,
        "crop window must slide right: first={first:.3} last={lastpt:.3}"
    );
    // window width constant: left + right equal at both ends
    let right = &tracks[1];
    let sum_first = first + right.points.first().unwrap().value;
    let sum_last = lastpt + right.points.last().unwrap().value;
    assert!(
        (sum_first - sum_last).abs() < 0.02,
        "crop window width must stay constant: {sum_first:.3} vs {sum_last:.3}"
    );
    let _ = std::fs::remove_file(media);
}

#[test]
fn preview_applies_effects_to_text_clips() {
    // Effect filters on text clips used to render in export but vanish in
    // preview — the rasterized text chain skipped the effect prefilter
    // stage. A blurred title must soften identically in both pipelines:
    // measured as fewer pure-white edge pixels than the clean render.
    fn build(blur: bool) -> rustcut::model::Project {
        let mut project = rustcut::model::Project::new("t", "t", 1280, 720, 30.0);
        let mut text = rustcut::model::Clip::new_text("t1", "EFFECT", 0.0, 2.0);
        let mut style = rustcut::model::TextStyle::default();
        style.font_size = 100.0;
        text.text_style = Some(style);
        if blur {
            text.effects.push(rustcut::model::Effect {
                id: "fx".into(),
                kind: rustcut::model::EffectKind::Blur,
                enabled: true,
                params: serde_json::json!({"sigma": 8.0}),
            });
        }
        let mut track = rustcut::model::Track {
            id: "tv".into(),
            name: "v".into(),
            kind: rustcut::model::TrackKind::Video,
            muted: false,
            visible: true,
            solo: false,
            locked: false,
            volume: 1.0,
            volume_keyframes: Vec::new(),
            ducking: 0.0,
            height: 42.0,
            clips: vec![rustcut::model::Clip::new_media(
                "base",
                "",
                rustcut::model::AssetType::Generated,
                0.0,
                2.0,
            )],
        };
        track.clips[0].color = Some("black".into());
        let mut text_track = track.clone();
        text_track.id = "tt".into();
        text_track.kind = rustcut::model::TrackKind::Text;
        text_track.clips = vec![text];
        project.tracks.push(track);
        project.tracks.push(text_track);
        project
    }
    fn white_pixels(project: &rustcut::model::Project) -> (usize, Vec<u8>) {
        let ppm = rustcut::render::render_preview_ppm(
            project,
            1.0,
            &rustcut::render::ExportConfig::default(),
        )
        .expect("preview renders");
        let mut parts = ppm.splitn(4, |b| *b == b'\n');
        parts.next(); parts.next(); parts.next();
        let data = parts.next().expect("raster").to_vec();
        let whites = data
            .as_chunks::<3>().0
            .iter()
            .filter(|px| px[0] > 240 && px[1] > 240 && px[2] > 240)
            .count();
        (whites, data)
    }
    let (clean_whites, clean_data) = white_pixels(&build(false));
    let (blurred_whites, blurred_data) = white_pixels(&build(true));
    assert!(clean_whites > 500, "clean text should have solid white core");
    assert!(
        blurred_whites < clean_whites * 3 / 4,
        "blur must soften edges: clean {clean_whites} vs blurred {blurred_whites}"
    );
    assert_ne!(clean_data, blurred_data, "effect must change the raster");
}

#[test]
fn caption_overlap_normalization_is_deterministic_and_nonoverlapping() {
    let mut captions = vec![
        rustcut::captions::Caption {
            start: 1.5,
            end: 4.0,
            text: "third".into(),
        },
        rustcut::captions::Caption {
            start: 0.0,
            end: 2.0,
            text: "first".into(),
        },
        rustcut::captions::Caption {
            start: 1.0,
            end: 1.2,
            text: "nested".into(),
        },
    ];
    rustcut::captions::normalize_overlaps(&mut captions);
    assert_eq!(captions.len(), 2);
    assert_eq!(captions[0].text, "first");
    assert_eq!(captions[0].start, 0.0);
    assert_eq!(captions[0].end, 2.0);
    assert_eq!(captions[1].text, "third");
    assert_eq!(captions[1].start, 2.0);
    assert_eq!(captions[1].end, 4.0);
    assert!(captions[0].end <= captions[1].start);
}

#[test]
fn cli_help_exits_successfully_on_stdout() {
    let help = std::process::Command::new(env!("CARGO_BIN_EXE_rustcut"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("usage:"));
    assert!(help.stderr.is_empty());

    let unknown = std::process::Command::new(env!("CARGO_BIN_EXE_rustcut"))
        .arg("definitely-unknown")
        .output()
        .unwrap();
    assert_eq!(unknown.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("usage:"));
}

#[test]
fn captions_import_creates_fresh_nonoverlapping_tracks() {
    let unique = format!("rustcut-captions-import-{}", std::process::id());
    let directory = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&directory).unwrap();
    let project_path = directory.join("project.json");
    let captions_path = directory.join("captions.srt");
    Project::new("captions-test", "captions test", 1280, 720, 30.0)
        .save_json(&project_path)
        .unwrap();
    std::fs::write(
        &captions_path,
        "1\n00:00:00,000 --> 00:00:02,000\nhello\n\n2\n00:00:01,000 --> 00:00:03,000\nworld\n",
    )
    .unwrap();
    for _ in 0..2 {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_rustcut"))
            .args([
                "captions-import",
                captions_path.to_str().unwrap(),
                project_path.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "captions-import failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let project = Project::load_json(&project_path).unwrap();
    project.validate().unwrap();
    let caption_tracks: Vec<_> = project
        .tracks
        .iter()
        .filter(|track| track.id.starts_with("caption-track-"))
        .collect();
    assert_eq!(caption_tracks.len(), 2);
    let mut ids = Vec::new();
    for track in caption_tracks {
        assert_eq!(track.clips.len(), 2);
        let mut clips = track.clips.clone();
        clips.sort_by(|left, right| left.timeline_start.total_cmp(&right.timeline_start));
        assert!(clips[0].end() <= clips[1].timeline_start + 0.000_001);
        ids.extend(clips.iter().map(|clip| clip.id.clone()));
    }
    ids.sort();
    let unique_count = ids.iter().collect::<std::collections::BTreeSet<_>>().len();
    assert_eq!(unique_count, ids.len());
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn markers_import_out_flag_writes_requested_project() {
    let unique = format!("rustcut-markers-import-{}", std::process::id());
    let directory = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&directory).unwrap();
    let project_path = directory.join("project.json");
    let markers_path = directory.join("markers.csv");
    let output_path = directory.join("with-markers.json");
    Project::new("markers-test", "markers test", 1280, 720, 30.0)
        .save_json(&project_path)
        .unwrap();
    std::fs::write(&markers_path, "time,name,color
1.5,beat,#ffcc00
").unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_rustcut"))
        .args([
            "markers-import",
            project_path.to_str().unwrap(),
            markers_path.to_str().unwrap(),
            "--out",
            output_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "markers-import failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let imported = Project::load_json(&output_path).unwrap();
    assert_eq!(imported.markers.len(), 1);
    assert_eq!(imported.markers[0].name, "beat");
    assert_eq!(imported.markers[0].time, 1.5);
    assert!(!std::path::Path::new("--out").exists());
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn documented_effect_transition_and_animation_catalog_names_deserialize() {
    use rustcut::model::{BlendMode, EffectKind, TransitionKind};

    let visual = [
        "brightness", "contrast", "saturation", "gamma", "temperature", "tint", "blur",
        "sharpen", "grayscale", "sepia", "invert", "hue_rotate", "vignette", "noise",
        "pixelate", "stabilize", "motion_blur", "video_denoise", "curves", "color_balance",
        "selective_color", "corner_pin", "chroma_key", "chromatic_aberration", "mirror", "lut",
        "dehaze", "drop_shadow", "corner_radius", "camera_shake", "deflicker", "deinterlace",
        "edge_detect", "emboss", "glitch", "lens_distortion", "levels", "lift_gamma_gain",
        "old_film", "posterize", "scanlines", "skin_smooth", "stroke", "vhs", "vibrance",
    ];
    let audio = [
        "echo", "compressor", "bass", "treble", "loudness_normalize", "noise_reduction",
        "noise_gate", "deesser", "voice_enhance", "pitch_shift", "reverb", "chorus",
        "flanger", "tremolo", "vibrato", "distortion", "parametric_eq", "audio_echo",
        "bitcrusher", "stereo_width", "channel_mapping", "amplify", "vocal_removal",
        "vocal_isolation",
    ];
    for name in visual
        .iter()
        .chain(audio.iter())
        .chain(["fade_in", "fade_out", "motion_interpolate"].iter())
    {
        let kind: EffectKind = serde_json::from_value(serde_json::Value::String((*name).into()))
            .unwrap_or_else(|error| panic!("effect {name} should deserialize: {error}"));
        assert_eq!(serde_json::to_value(kind).unwrap(), serde_json::json!(name));
    }
    assert_eq!(EffectKind::all_video().len(), visual.len());
    assert_eq!(EffectKind::all_audio().len(), audio.len());

    let transitions = [
        "dissolve", "fade_black", "fade_white", "wipe_left", "wipe_right", "wipe_up",
        "wipe_down", "slide_left", "slide_right", "slide_up", "slide_down", "circle_open",
        "circle_close", "circle_crop", "rect_crop", "distance", "radial", "smooth_left",
        "smooth_right", "smooth_up", "smooth_down", "vert_open", "vert_close", "horz_open",
        "horz_close", "pixelize", "diag_tl", "diag_tr", "diag_bl", "diag_br", "hl_slice",
        "hr_slice", "vu_slice", "vd_slice", "fade_grays", "wipe_tl", "wipe_tr", "wipe_bl",
        "wipe_br", "squeeze_h", "squeeze_v", "hblur",
    ];
    assert_eq!(TransitionKind::all().len(), transitions.len());
    for (kind, name) in TransitionKind::all().into_iter().zip(transitions) {
        assert_eq!(serde_json::to_value(kind).unwrap(), serde_json::json!(name));
    }

    let blends = [
        "normal", "add", "multiply", "screen", "overlay", "darken", "lighten", "difference",
        "exclusion", "hard_light", "soft_light", "burn", "dodge", "subtract",
    ];
    assert_eq!(BlendMode::all().len(), blends.len());
    for (kind, name) in BlendMode::all().into_iter().zip(blends) {
        assert_eq!(serde_json::to_value(kind).unwrap(), serde_json::json!(name));
    }

    let animations = [
        "fade_in", "fade_out", "zoom_in", "zoom_out", "slide_in_left", "slide_in_right",
        "slide_out_left", "slide_out_right", "rotate_in", "rotate_out", "spin", "bounce_in",
        "shake", "ken_burns", "typewriter", "fade_up",
    ];
    for name in animations {
        assert!(
            rustcut::commands::ClipAnimationPreset::from_name(name).is_some(),
            "animation preset {name} should deserialize"
        );
    }
}

#[test]
fn cli_effect_custom_stores_validated_filter_kind() {
    let unique = format!("rustcut-custom-effect-{}", std::process::id());
    let directory = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&directory).unwrap();
    let project_path = directory.join("project.json");
    let output_path = directory.join("edited.json");
    project().save_json(&project_path).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_rustcut"))
        .args([
            "edit",
            project_path.to_str().unwrap(),
            "effect",
            "a",
            "custom",
            "scale=iw/2:ih/2",
            "--out",
            output_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "custom effect edit failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let edited = Project::load_json(&output_path).unwrap();
    let effect = &edited.tracks[0].clips[0].effects[0];
    assert_eq!(
        effect.kind,
        EffectKind::Custom("scale=iw/2:ih/2".into())
    );
    assert_eq!(
        serde_json::to_value(&effect.kind).unwrap(),
        serde_json::json!({"custom":"scale=iw/2:ih/2"})
    );
    let invalid = std::process::Command::new(env!("CARGO_BIN_EXE_rustcut"))
        .args([
            "edit",
            project_path.to_str().unwrap(),
            "effect",
            "a",
            "custom",
            "scale=iw/2:ih/2;overlay",
            "--out",
            directory.join("invalid.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("custom filters"));
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn project_load_normalizes_old_schema_and_rejects_future_schema() {
    let unique = format!("rustcut-schema-test-{}", std::process::id());
    let directory = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&directory).unwrap();
    let project_path = directory.join("project.json");
    Project::new("schema-test", "schema test", 1280, 720, 30.0)
        .save_json(&project_path)
        .unwrap();
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&project_path).unwrap()).unwrap();
    json["schema_version"] = serde_json::json!(1);
    std::fs::write(&project_path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    let loaded = Project::load_json(&project_path).unwrap();
    assert_eq!(loaded.schema_version, rustcut::model::CURRENT_SCHEMA_VERSION);
    json.as_object_mut().unwrap().remove("schema_version");
    std::fs::write(&project_path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    let loaded = Project::load_json(&project_path).unwrap();
    assert_eq!(loaded.schema_version, rustcut::model::CURRENT_SCHEMA_VERSION);
    json["schema_version"] = serde_json::json!(999);
    std::fs::write(&project_path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    let error = Project::load_json(&project_path).unwrap_err().to_string();
    assert!(error.contains("newer than supported"), "{error}");
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn cli_import_classifies_still_images_with_default_duration() {
    let unique = format!("rustcut-image-import-{}", std::process::id());
    let directory = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&directory).unwrap();
    let image_path = directory.join("still.png");
    let project_path = directory.join("image-project.json");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:size=32x32",
            "-frames:v",
            "1",
            image_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(generated.status.success());
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_rustcut"))
        .args([
            "import",
            image_path.to_str().unwrap(),
            project_path.to_str().unwrap(),
            "image import",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "image import failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let project = Project::load_json(&project_path).unwrap();
    project.validate().unwrap();
    let clip = &project.tracks[0].clips[0];
    assert_eq!(clip.asset.media_type, AssetType::Image);
    assert_eq!(clip.duration, 5.0);
    assert_eq!(project.duration(), 5.0);
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn cut_silence_cli_generates_unique_clip_ids_across_clips() {
    let unique = format!("rustcut-cut-silence-cli-{}", std::process::id());
    let directory = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&directory).unwrap();
    let audio_path = directory.join("speech.wav");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            r"aevalsrc=sin(440*2*PI*t)*lt(t\,0.4):s=48000:d=1.2",
            audio_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(generated.status.success());
    let mut project = Project::new("silence-cli", "silence cli", 1280, 720, 30.0);
    let mut clips = Vec::new();
    for index in 0..2 {
        let mut audio = clip(&format!("voice{index}"), index as f64 * 2.0, 1.2);
        audio.asset.path = audio_path.to_string_lossy().into_owned();
        audio.asset.media_type = AssetType::Audio;
        clips.push(audio);
    }
    project.tracks.push(Track {
        id: "audio".into(),
        name: "audio".into(),
        kind: TrackKind::Audio,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips,
    });
    let first_path = directory.join("first.json");
    let intermediate_path = directory.join("intermediate.json");
    let second_path = directory.join("second.json");
    project.save_json(&first_path).unwrap();
    for (clip_id, input_path, output_path) in [
        ("voice0", &first_path, &intermediate_path),
        ("voice1", &intermediate_path, &second_path),
    ] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_rustcut"))
            .args([
                "edit",
                input_path.to_str().unwrap(),
                "cut-silence",
                clip_id,
                "--out",
                output_path.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "cut-silence failed for {clip_id}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let edited = Project::load_json(&second_path).unwrap();
    edited.validate().unwrap();
    let mut ids: Vec<_> = edited
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter().map(|clip| clip.id.clone()))
        .collect();
    ids.sort();
    let unique_count = ids.iter().collect::<std::collections::BTreeSet<_>>().len();
    assert_eq!(unique_count, ids.len(), "duplicate clip ids: {ids:?}");
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn project_font_paths_roundtrip_project_relative() {
    let unique = format!("rustcut-font-path-test-{}", std::process::id());
    let directory = std::env::temp_dir().join(unique);
    let font_dir = directory.join("fonts");
    std::fs::create_dir_all(&font_dir).unwrap();
    std::fs::write(font_dir.join("Custom.ttf"), b"test font").unwrap();
    let mut project = Project::new("font-test", "font test", 1280, 720, 30.0);
    let mut text = clip("title", 0.0, 1.0);
    text.asset.path.clear();
    text.asset.media_type = AssetType::Text;
    text.text_content = Some("title".into());
    let mut style = rustcut::model::TextStyle::default();
    style.font_file = Some("fonts/Custom.ttf".into());
    text.text_style = Some(style);
    project.tracks.push(Track {
        id: "text".into(),
        name: "text".into(),
        kind: TrackKind::Text,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![text],
    });
    let project_path = directory.join("project.json");
    project.save_json(&project_path).unwrap();
    let serialized: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&project_path).unwrap()).unwrap();
    assert_eq!(
        serialized["tracks"][0]["clips"][0]["text_style"]["font_file"],
        serde_json::json!("fonts/Custom.ttf")
    );
    let loaded = Project::load_json(&project_path).unwrap();
    let font = loaded.tracks[0].clips[0]
        .text_style
        .as_ref()
        .and_then(|style| style.font_file.as_deref())
        .unwrap();
    assert_eq!(
        font,
        font_dir.join("Custom.ttf").to_string_lossy().as_ref(),
        "relative font paths must resolve beside the project file"
    );
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn bundle_roundtrip_recursively_includes_compound_project_resources() {
    let unique = format!("rustcut-bundle-compound-{}", std::process::id());
    let directory = std::env::temp_dir().join(unique);
    let outer_dir = directory.join("outer");
    let inner_dir = directory.join("inner");
    let extracted = directory.join("extracted");
    std::fs::create_dir_all(&outer_dir).unwrap();
    std::fs::create_dir_all(&inner_dir).unwrap();
    std::fs::write(inner_dir.join("inner.mp4"), b"inner media").unwrap();
    std::fs::write(inner_dir.join("Inner.ttf"), b"inner font").unwrap();

    let mut inner = Project::new("inner", "inner", 1280, 720, 30.0);
    let mut inner_clip = clip("inner-video", 0.0, 1.0);
    inner_clip.asset.path = inner_dir.join("inner.mp4").to_string_lossy().into_owned();
    let mut style = rustcut::model::TextStyle::default();
    style.font_file = Some(inner_dir.join("Inner.ttf").to_string_lossy().into_owned());
    inner_clip.text_style = Some(style);
    inner.tracks.push(Track {
        id: "inner-video".into(),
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
        clips: vec![inner_clip],
    });
    let inner_project_path = inner_dir.join("inner.project.json");
    inner.save_json(&inner_project_path).unwrap();

    let mut outer = Project::new("outer", "outer", 1280, 720, 30.0);
    let mut compound = clip("compound", 0.0, 1.0);
    compound.asset.path = inner_project_path.to_string_lossy().into_owned();
    compound.asset.media_type = AssetType::Compound;
    outer.tracks.push(Track {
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
        clips: vec![compound],
    });
    let outer_project_path = outer_dir.join("outer.project.json");
    outer.save_json(&outer_project_path).unwrap();
    let bundle = directory.join("bundle.tar.gz");
    let bundle_output = std::process::Command::new(env!("CARGO_BIN_EXE_rustcut"))
        .args(["bundle", outer_project_path.to_str().unwrap(), bundle.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        bundle_output.status.success(),
        "bundle failed: {}",
        String::from_utf8_lossy(&bundle_output.stderr)
    );
    let listing = std::process::Command::new("tar")
        .args(["-tzf", bundle.to_str().unwrap()])
        .output()
        .unwrap();
    let names = String::from_utf8_lossy(&listing.stdout);
    assert!(names.contains("inner.project.json"), "compound project missing: {names}");
    assert!(names.contains("inner.mp4"), "compound media missing: {names}");
    assert!(names.contains("Inner.ttf"), "compound font missing: {names}");

    let unbundle_output = std::process::Command::new(env!("CARGO_BIN_EXE_rustcut"))
        .args(["unbundle", bundle.to_str().unwrap(), extracted.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        unbundle_output.status.success(),
        "unbundle failed: {}",
        String::from_utf8_lossy(&unbundle_output.stderr)
    );
    let loaded_outer = Project::load_json(extracted.join("project.json")).unwrap();
    let nested_path = &loaded_outer.tracks[0].clips[0].asset.path;
    let loaded_inner = Project::load_json(nested_path).unwrap();
    assert!(
        std::path::Path::new(&loaded_inner.tracks[0].clips[0].asset.path).is_file(),
        "nested media path does not resolve after unbundle"
    );
    let font = loaded_inner.tracks[0].clips[0]
        .text_style
        .as_ref()
        .and_then(|style| style.font_file.as_deref())
        .unwrap();
    assert!(
        std::path::Path::new(font).is_file(),
        "nested font path does not resolve after unbundle: {font}"
    );
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn bundle_roundtrip_includes_media_pool_and_font_files() {
    let unique = format!("rustcut-bundle-resources-{}", std::process::id());
    let directory = std::env::temp_dir().join(unique);
    let source_dir = directory.join("source");
    let extracted = directory.join("extracted");
    std::fs::create_dir_all(&source_dir).unwrap();
    for relative in ["clip.mp4", "pool.wav", "Custom.ttf"] {
        std::fs::write(source_dir.join(relative), format!("payload-{relative}")).unwrap();
    }
    let mut project = Project::new("bundle-resources", "bundle resources", 1280, 720, 30.0);
    let mut video = clip("video", 0.0, 1.0);
    video.asset.path = source_dir.join("clip.mp4").to_string_lossy().into_owned();
    let mut text = clip("title", 0.0, 1.0);
    text.asset.path.clear();
    text.asset.media_type = AssetType::Text;
    text.text_content = Some("title".into());
    let mut style = rustcut::model::TextStyle::default();
    style.font_file = Some(source_dir.join("Custom.ttf").to_string_lossy().into_owned());
    text.text_style = Some(style);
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
        clips: vec![video],
    });
    project.tracks.push(Track {
        id: "text".into(),
        name: "text".into(),
        kind: TrackKind::Text,
        muted: false,
        visible: true,
        solo: false,
        locked: false,
        volume: 1.0,
        volume_keyframes: Vec::new(),
        ducking: 0.0,
        height: 42.0,
        clips: vec![text],
    });
    project.media_pool.push(AssetRef {
        path: source_dir.join("pool.wav").to_string_lossy().into_owned(),
        proxy_path: None,
        media_type: AssetType::Audio,
    });
    let source_project = source_dir.join("project.json");
    project.save_json(&source_project).unwrap();
    let bundle = directory.join("bundle.tar.gz");
    let bundle_output = std::process::Command::new(env!("CARGO_BIN_EXE_rustcut"))
        .args(["bundle", source_project.to_str().unwrap(), bundle.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        bundle_output.status.success(),
        "bundle failed: {}",
        String::from_utf8_lossy(&bundle_output.stderr)
    );
    let listing = std::process::Command::new("tar")
        .args(["-tzf", bundle.to_str().unwrap()])
        .output()
        .unwrap();
    let names = String::from_utf8_lossy(&listing.stdout);
    assert!(names.contains("clip.mp4"), "bundle missing clip media: {names}");
    assert!(names.contains("pool.wav"), "bundle missing media-pool asset: {names}");
    assert!(names.contains("Custom.ttf"), "bundle missing font file: {names}");
    let unbundle_output = std::process::Command::new(env!("CARGO_BIN_EXE_rustcut"))
        .args(["unbundle", bundle.to_str().unwrap(), extracted.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        unbundle_output.status.success(),
        "unbundle failed: {}",
        String::from_utf8_lossy(&unbundle_output.stderr)
    );
    let loaded = Project::load_json(extracted.join("project.json")).unwrap();
    assert!(std::path::Path::new(&loaded.tracks[0].clips[0].asset.path).is_file());
    assert!(std::path::Path::new(&loaded.media_pool[0].path).is_file());
    let font = loaded.tracks[1].clips[0]
        .text_style
        .as_ref()
        .and_then(|style| style.font_file.as_deref())
        .unwrap();
    assert!(std::path::Path::new(font).is_file(), "font missing after unbundle: {font}");
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn bundle_roundtrip_handles_text_clips_and_relative_media() {
    let unique = format!("rustcut-bundle-test-{}", std::process::id());
    let directory = std::env::temp_dir().join(unique);
    let bundle = directory.join("showcase.tar.gz");
    let extracted = directory.join("extracted");
    std::fs::create_dir_all(&directory).unwrap();
    let project_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/showcase/showcase.project.json"
    );
    let bundle_output = std::process::Command::new(env!("CARGO_BIN_EXE_rustcut"))
        .args(["bundle", project_path, bundle.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        bundle_output.status.success(),
        "bundle failed: {}",
        String::from_utf8_lossy(&bundle_output.stderr)
    );
    let unbundle_output = std::process::Command::new(env!("CARGO_BIN_EXE_rustcut"))
        .args(["unbundle", bundle.to_str().unwrap(), extracted.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        unbundle_output.status.success(),
        "unbundle failed: {}",
        String::from_utf8_lossy(&unbundle_output.stderr)
    );
    let project = Project::load_json(extracted.join("project.json")).unwrap();
    project.validate().unwrap();
    assert!(
        project
            .tracks
            .iter()
            .flat_map(|track| &track.clips)
            .filter(|clip| clip.asset.media_type == AssetType::Text)
            .all(|clip| clip.asset.path.is_empty()),
        "text clips must keep empty asset paths rather than resolving to the project directory"
    );
    assert!(
        project
            .tracks
            .iter()
            .flat_map(|track| &track.clips)
            .filter(|clip| matches!(clip.asset.media_type, AssetType::Video | AssetType::Audio))
            .all(|clip| std::path::Path::new(&clip.asset.path).is_file()),
        "bundled media paths must resolve to extracted files"
    );
    assert!(!extracted.join("project.json.bak").exists());
    let _ = std::fs::remove_dir_all(directory);
}
