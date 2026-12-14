//! CPU template-matching motion tracking: decode a clip's frames at low
//! resolution, follow a high-texture template across frames, and emit
//! keyframe tracks describing the motion — usable both to stabilize the
//! tracked clip itself and to attach overlay motion to background movement.

use crate::media::probe_media;
use crate::model::{Clip, Easing, Keyframe, KeyframeTrack};
use std::process::{Command as ProcessCommand, Stdio};

pub fn track_center_motion(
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
    // search radius adapts to how far the template actually moved last
    // frame — fast motion widens the net, static shots shrink it, which
    // is both faster and less prone to jumping to a lookalike texture
    let mut radius = 12isize;
    // critically-damped smoothing state: raw matches jitter pixel-to-pixel,
    // so keyframes are emitted from the smoothed position while the raw
    // match only corrects it — tracking survives brief occlusions instead
    // of snapping back and forth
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
            // constant-velocity prediction: search centers on where the
            // template should be, not where it was — without this the
            // radius has to cover the whole per-frame displacement and
            // fast pans fall out of the search window
            let guess_x = (smooth_x + velocity_x).round() as isize;
            let guess_y = (smooth_y + velocity_y).round() as isize;
            let previous_x = smooth_x;
            let previous_y = smooth_y;
            let mut best_x = guess_x;
            let mut best_y = guess_y;
            let mut best_scale = smooth_scale;
            let mut best_error = f64::MAX;
            // coarse multi-scale pass: approaching/receding motion changes
            // the template's apparent size, so each candidate is scored at
            // three scales and the best scale feeds the emitted scale track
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
                // normalized cross-correlation: mean-subtracted and
                // energy-normalized, so the match is invariant to brightness
                // and contrast shifts across frames (exposure flicker,
                // auto-exposure hunting) that raw SAD matching would chase
                let correlation =
                    dot / (template_sample_energy * candidate_energy.max(0.000_001)).sqrt();
                let error = 1.0 - correlation;
                if error < best_error {
                    best_error = error;
                    best_rotation = smooth_rotation + degrees;
                }
            }
            // below this correlation the match is noise, not motion —
            // better to hold the last smoothed position through the
            // occlusion than emit a jump to wherever noise won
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

/// Face-following variant of the template tracker: seeds the template
/// from a detected face region in the first frame (brightest skin-tone-
/// like cluster near frame center) rather than the geometric center, then
/// runs the same NCC pursuit. Used by face-blur and face-pin overlays.
pub fn track_face_motion(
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


/// Multi-point planar tracker: follows a constellation of small
/// templates spread across the frame and solves their collective
/// displacement into translation/scale/rotation — robust where a single
/// template would slide off featureless areas, at the cost of decode and
/// matching time roughly linear in the point count.
pub fn track_planar_motion(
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
