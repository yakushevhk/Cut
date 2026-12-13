//! Auto-reframe: CapCut's signature vertical-conversion feature. Analyze
//! where the action is in each frame (motion-energy centroid), then emit
//! animated crop keyframes that keep the action centered inside a narrow
//! target aspect — turning landscape footage into vertical video without
//! manual keyframing.

use crate::media::probe_media;
use crate::model::{Clip, Easing, Keyframe, KeyframeTrack};
use std::process::{Command as ProcessCommand, Stdio};

/// Motion centroid samples: (time in clip-local seconds, horizontal center
/// of action normalized 0..1 across the source width).
pub fn analyze_motion_centers(
    clip: &Clip,
    frame_rate: f64,
) -> Result<Vec<(f64, f64)>, String> {
    let info = probe_media(&clip.asset.path).map_err(|error| error.to_string())?;
    let source_width = info.width.ok_or("video width unavailable")?;
    let source_height = info.height.ok_or("video height unavailable")?;
    let width = source_width.clamp(32, 160) & !1;
    let height = ((source_height as f64 * width as f64 / source_width.max(1) as f64).round() as u32)
        .max(32)
        & !1;
    let fps = frame_rate.clamp(4.0, 10.0);
    let duration = clip.source_duration().clamp(0.3, 30.0);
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
                "{}scale={width}:{height},fps={fps:.3},format=gray",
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
    let frame_size = width as usize * height as usize;
    let frames = output.stdout;
    let frame_count = frames.len() / frame_size;
    if frame_count < 2 {
        return Err("not enough frames to analyze motion".into());
    }
    let mut centers = Vec::new();
    // exponential smoothing so one noisy frame never yanks the crop window;
    // the constant trades responsiveness against jitter — 0.25 settles in
    // roughly four frames at analysis fps
    let mut smoothed: Option<f64> = None;
    for index in 1..frame_count {
        let previous = &frames[(index - 1) * frame_size..index * frame_size];
        let current = &frames[index * frame_size..(index + 1) * frame_size];
        let mut weighted_x = 0.0f64;
        let mut total_weight = 0.0f64;
        // static detail (edges, texture) produces diffs only where motion
        // occurs, so diff energy is already motion-weighted; a floor keeps
        // sensor noise from diffusing the centroid
        for y in 0..height as usize {
            for x in 0..width as usize {
                let diff = (current[y * width as usize + x] as i32
                    - previous[y * width as usize + x] as i32)
                    .unsigned_abs() as f64;
                if diff > 12.0 {
                    weighted_x += x as f64 * diff;
                    total_weight += diff;
                }
            }
        }
        let time = index as f64 / fps;
        if total_weight < width as f64 * height as f64 * 0.5 {
            // essentially static frame: hold the last position rather than
            // jumping to the center of faint noise
            if let Some(held) = smoothed {
                centers.push((time, held));
            }
            continue;
        }
        let centroid = (weighted_x / total_weight) / width as f64;
        let next = match smoothed {
            Some(previous_smooth) => previous_smooth + (centroid - previous_smooth) * 0.25,
            None => centroid,
        };
        smoothed = Some(next);
        centers.push((time, next));
    }
    if centers.len() < 2 {
        return Err("no usable motion found".into());
    }
    Ok(centers)
}

/// Build crop.left/crop.right keyframe tracks that keep the action centered
/// in a window of `target_aspect` (width/height). Vertical content crops the
/// sides; the window width fraction comes straight from the aspect math.
pub fn reframe_keyframes(
    centers: &[(f64, f64)],
    source_width: u32,
    source_height: u32,
    target_aspect: f64,
) -> Option<Vec<KeyframeTrack>> {
    let window = (target_aspect * source_height as f64 / source_width as f64).min(1.0);
    if window >= 0.999 {
        // target is wider than the source — nothing to crop horizontally
        return None;
    }
    let half = window / 2.0;
    let margin = 0.5 - half;
    let mut left_points = Vec::new();
    let mut right_points = Vec::new();
    for &(time, center) in centers {
        // crop.left/right are fractions of width removed from each edge;
        // centering the window on the action, clamped inside the frame
        let window_center = center.clamp(half, 1.0 - half);
        let left = (window_center - half).clamp(0.0, margin * 2.0);
        let right = (1.0 - window - left).max(0.0);
        left_points.push(Keyframe {
            time,
            value: left,
            easing: Easing::Linear,
            bezier: None,
        });
        right_points.push(Keyframe {
            time,
            value: right,
            easing: Easing::Linear,
            bezier: None,
        });
    }
    Some(vec![
        KeyframeTrack {
            property: "crop.left".into(),
            points: left_points,
        },
        KeyframeTrack {
            property: "crop.right".into(),
            points: right_points,
        },
    ])
}
