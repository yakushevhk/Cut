//! Keyframe interpolation and time-remapping math.
//!
//! Every animatable scalar in the editor (opacity, position, volume,
//! mask geometry, effect parameters) is a piecewise curve of keyframe
//! points. This module is the single authority on how those curves are
//! sampled: linear/ease-in/ease-out/ease-in-out/cubic-bezier/hold
//! interpolation, plus the piecewise-integration math that maps timeline
//! time onto source time for speed-ramped clips. Both the FFmpeg filter
//! generator and the CPU compositor sample through these functions so
//! preview and export can never disagree about a curve's shape.

use crate::model::{Clip, Easing, Keyframe};

/// Samples an animatable property at one instant. Segment shapes:
/// hold steps at the keyframe, linear/ease interpolates, bezier uses
/// the control points as cubic velocity shaping (x is time-normalized,
/// not spatial). Before the first keyframe the first value holds; after
/// the last, the last — properties never snap back to defaults, which
/// is what users expect when animating a position into place.
pub fn sample_keyframes(points: &[Keyframe], time: f64) -> Option<f64> {
    if points.is_empty() || !time.is_finite() {
        return None;
    }
    let mut points: Vec<&Keyframe> = points.iter().collect();
    points.sort_by(|a, b| {
        a.time
            .partial_cmp(&b.time)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if time <= points[0].time {
        return Some(points[0].value);
    }
    if time >= points[points.len() - 1].time {
        return Some(points[points.len() - 1].value);
    }
    for pair in points.windows(2) {
        let left = pair[0];
        let right = pair[1];
        if time >= left.time && time <= right.time {
            if right.easing == Easing::Hold || (right.time - left.time).abs() < f64::EPSILON {
                return Some(left.value);
            }
            let linear = (time - left.time) / (right.time - left.time);
            let t = ease_keyframe(linear.clamp(0.0, 1.0), right);
            return Some(left.value + (right.value - left.value) * t);
        }
    }
    Some(points[points.len() - 1].value)
}

/// Integrates a clip's speed curve to map timeline-local time to source
/// media time. This is the exact inverse of what ffmpeg's PTS arithmetic
/// must reproduce downstream — the function is the shared reference both
/// preview and export are validated against, because an off-by-one-frame
/// speed ramp reads as a visible stutter at every keyframe boundary.
pub fn speed_ramp_source_offset(clip: &Clip, local_time: f64) -> f64 {
    let Some(track) = clip
        .keyframes
        .iter()
        .find(|track| track.property == "speed" && track.points.len() > 1)
    else {
        return local_time.max(0.0) * clip.speed;
    };
    let mut points = track.points.clone();
    points.sort_by(|left, right| left.time.total_cmp(&right.time));
    if points.is_empty() {
        return local_time.max(0.0) * clip.speed;
    }
    if local_time < 0.0 {
        return local_time * points[0].value.max(0.01);
    }
    let time = local_time;
    let mut consumed = 0.0;
    let mut cursor_time = 0.0;
    let mut cursor_speed = points[0].value.max(0.01);
    if time <= points[0].time {
        return time * cursor_speed;
    }
    consumed += (points[0].time - cursor_time).max(0.0) * cursor_speed;
    cursor_time = points[0].time;
    for pair in points.windows(2) {
        let left = &pair[0];
        let right = &pair[1];
        if time <= cursor_time {
            break;
        }
        let segment_end = right.time.min(time);
        if segment_end <= cursor_time {
            cursor_time = right.time;
            cursor_speed = right.value.max(0.01);
            continue;
        }
        let span = (right.time - left.time).max(0.000_001);
        let left_speed = left.value.max(0.01);
        let right_speed = if right.easing == Easing::Hold {
            left_speed
        } else {
            right.value.max(0.01)
        };
        let integrate_linear = |end_time: f64| {
            let elapsed = (end_time - left.time).max(0.0);
            if (right_speed - left_speed).abs() < 0.000_001 {
                left_speed * elapsed
            } else {
                let speed_at = |at: f64| left_speed + (right_speed - left_speed) * at / span;
                // Integral of a linear speed curve over output time is a trapezoid.
                elapsed * (left_speed + speed_at(end_time)) / 2.0
            }
        };
        consumed += integrate_linear(segment_end) - integrate_linear(cursor_time.max(left.time));
        cursor_time = right.time;
        cursor_speed = right.value.max(0.01);
        if time <= right.time {
            return consumed;
        }
    }
    consumed + (time - cursor_time).max(0.0) * cursor_speed
}

pub fn animated_property(clip: &Clip, property: &str, local_time: f64, base: f64) -> f64 {
    clip.keyframes
        .iter()
        .find(|track| track.property == property)
        .and_then(|track| sample_keyframes(&track.points, local_time))
        .unwrap_or(base)
}

pub fn ffmpeg_keyframed_expression(
    clip: &Clip,
    property: &str,
    base: f64,
    clip_start: f64,
    time_var: &str,
) -> String {
    let Some(track) = clip
        .keyframes
        .iter()
        .find(|track| track.property == property)
    else {
        return format_number(base);
    };
    ffmpeg_keyframe_track_expression(track, base, clip_start, time_var)
}

pub fn ffmpeg_keyframe_track_expression(
    track: &crate::model::KeyframeTrack,
    base: f64,
    clip_start: f64,
    time_var: &str,
) -> String {
    if track.points.is_empty() {
        return format_number(base);
    }
    let mut points = track.points.clone();
    points.sort_by(|a, b| {
        a.time
            .partial_cmp(&b.time)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if points.len() == 1 {
        return format_number(points[0].value);
    }

    let first = &points[0];
    let last = &points[points.len() - 1];
    let mut expression = format_number(last.value);
    for pair in points.windows(2).rev() {
        let left = &pair[0];
        let right = &pair[1];
        let start_time = clip_start + left.time;
        let end_time = clip_start + right.time;
        let duration = (right.time - left.time).max(0.000_001);
        let u = format!(
            "({}-{})/{}",
            time_var,
            format_number(start_time),
            format_number(duration)
        );
        let segment = if right.easing == Easing::Hold {
            format_number(left.value)
        } else if right.easing == Easing::Bezier {
            ffmpeg_bezier_segment_expression(left, right, start_time, end_time, time_var)
        } else {
            let eased = match right.easing {
                Easing::Linear => u.clone(),
                Easing::Hold => "0".to_string(),
                Easing::EaseIn => format!("({u})*({u})*({u})"),
                Easing::EaseOut => format!("(1-pow(1-({u}),3))"),
                Easing::EaseInOut => {
                    format!("if(lt(({u}),0.5),4*({u})*({u})*({u}),1-pow(-2*({u})+2,3)/2)")
                }
                Easing::Bezier => unreachable!(),
            };
            format!(
                "{}+({}-{})*({})",
                format_number(left.value),
                format_number(right.value),
                format_number(left.value),
                eased
            )
        };
        expression = format!(
            "if(lt({},{}),{},{})",
            time_var,
            format_number(end_time),
            segment,
            expression
        );
    }
    format!(
        "if(lt({},{}),{},{})",
        time_var,
        format_number(clip_start + first.time),
        format_number(first.value),
        expression
    )
}

pub fn clip_volume_expression(clip: &crate::model::Clip) -> Option<String> {
    let clip_track = clip
        .keyframes
        .iter()
        .find(|track| track.property == "volume" && !track.points.is_empty());
    let automation_track = clip
        .keyframes
        .iter()
        .find(|track| track.property == "track.volume" && !track.points.is_empty());
    if clip_track.is_none() && automation_track.is_none() && (clip.volume - 1.0).abs() < 0.000_001 {
        return None;
    }
    let mut expression = if let Some(track) = clip_track {
        ffmpeg_keyframe_track_expression(track, clip.volume, 0.0, "t")
    } else {
        format_number(clip.volume)
    };
    if let Some(track) = automation_track {
        let automation = ffmpeg_keyframe_track_expression(track, 1.0, clip.timeline_start, "t");
        expression = format!("({expression})*({automation})");
    }
    Some(expression)
}

pub fn clip_pan_volume_expressions(clip: &crate::model::Clip) -> Option<(String, String)> {
    let track = clip
        .keyframes
        .iter()
        .find(|track| track.property == "pan" && track.points.len() > 1)?;
    let pan = ffmpeg_keyframe_track_expression(track, clip.pan, 0.0, "t");
    Some((
        format!("min(max(1-max(({pan}),0),0),1)"),
        format!("min(max(1+min(({pan}),0),0),1)"),
    ))
}

pub fn master_volume_filter(project: &crate::model::Project) -> Option<String> {
    let Some(track) = project
        .master_keyframes
        .iter()
        .find(|track| track.property == "master.volume" && !track.points.is_empty())
    else {
        return ((project.master_volume - 1.0).abs() > 0.000_001)
            .then(|| format!("volume={}", format_number(project.master_volume)));
    };
    let expression = ffmpeg_keyframe_track_expression(track, project.master_volume, 0.0, "t");
    Some(format!("volume='{}':eval=frame", expression))
}

fn bezier_controls(keyframe: &Keyframe) -> [f64; 4] {
    let controls = keyframe.bezier.unwrap_or([0.42, 0.0, 0.58, 1.0]);
    [
        controls[0].clamp(0.0, 1.0),
        controls[1].clamp(-1.0, 2.0),
        controls[2].clamp(0.0, 1.0),
        controls[3].clamp(-1.0, 2.0),
    ]
}

fn cubic_component(t: f64, control_a: f64, control_b: f64) -> f64 {
    let inverse = 1.0 - t;
    3.0 * inverse * inverse * t * control_a + 3.0 * inverse * t * t * control_b + t * t * t
}

fn cubic_bezier_progress(x: f64, controls: [f64; 4]) -> f64 {
    let x = x.clamp(0.0, 1.0);
    let mut lower = 0.0;
    let mut upper = 1.0;
    let mut t = x;
    for _ in 0..24 {
        let estimate = cubic_component(t, controls[0], controls[2]);
        if (estimate - x).abs() < 0.000_001 {
            break;
        }
        if estimate < x {
            lower = t;
        } else {
            upper = t;
        }
        t = (lower + upper) / 2.0;
    }
    cubic_component(t, controls[1], controls[3])
}

fn ease_keyframe(t: f64, keyframe: &Keyframe) -> f64 {
    if keyframe.easing == Easing::Bezier {
        cubic_bezier_progress(t, bezier_controls(keyframe))
    } else {
        ease(t, keyframe.easing)
    }
}

fn ffmpeg_bezier_segment_expression(
    left: &Keyframe,
    right: &Keyframe,
    start_time: f64,
    end_time: f64,
    time_var: &str,
) -> String {
    const STEPS: usize = 8;
    let controls = bezier_controls(right);
    let mut times = Vec::new();
    let mut values = Vec::new();
    for step in 0..=STEPS {
        let progress = step as f64 / STEPS as f64;
        times.push(start_time + (end_time - start_time) * progress);
        values.push(
            left.value + (right.value - left.value) * cubic_bezier_progress(progress, controls),
        );
    }
    let mut expression = format_number(values[STEPS]);
    for step in (0..STEPS).rev() {
        let duration = (times[step + 1] - times[step]).max(0.000_001);
        let segment = format!(
            "{}+({}-{})*({}-{})/{}",
            format_number(values[step]),
            format_number(values[step + 1]),
            format_number(values[step]),
            time_var,
            format_number(times[step]),
            format_number(duration)
        );
        expression = format!(
            "if(lt({},{}),{},{})",
            time_var,
            format_number(times[step + 1]),
            segment,
            expression
        );
    }
    expression
}

fn format_number(value: f64) -> String {
    let mut text = format!("{value:.6}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" { "0".into() } else { text }
}

pub fn ease(t: f64, easing: Easing) -> f64 {
    match easing {
        Easing::Linear | Easing::Hold => t,
        Easing::EaseIn => t * t * t,
        Easing::EaseOut => 1.0 - (1.0 - t).powi(3),
        Easing::EaseInOut => {
            if t < 0.5 {
                4.0 * t * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
            }
        }
        Easing::Bezier => cubic_bezier_progress(t, [0.42, 0.0, 0.58, 1.0]),
    }
}

/// Slice keyframe tracks to a source-time window of a constant-speed clip,
/// shifting them into the sliced segment's local time. Used by silence
/// cutting when splitting one clip into audible segments.
pub fn slice_constant_speed_keyframes(
    tracks: &[crate::model::KeyframeTrack],
    source_start: f64,
    source_end: f64,
    speed: f64,
) -> Vec<crate::model::KeyframeTrack> {
    let speed = speed.max(0.000_001);
    tracks
        .iter()
        .filter_map(|track| {
            let points = track
                .points
                .iter()
                .filter_map(|point| {
                    let source_time = point.time * speed;
                    ((source_start - 0.000_001..=source_end + 0.000_001).contains(&source_time))
                        .then(|| crate::model::Keyframe {
                            time: ((source_time - source_start) / speed).max(0.0),
                            value: point.value,
                            easing: point.easing,
                            bezier: point.bezier,
                        })
                })
                .collect::<Vec<_>>();
            (!points.is_empty()).then(|| crate::model::KeyframeTrack {
                property: track.property.clone(),
                points,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Keyframe;

    fn key(time: f64, value: f64, easing: Easing) -> Keyframe {
        Keyframe {
            time,
            value,
            easing,
            bezier: None,
        }
    }

    #[test]
    fn interpolates_linear_keyframes() {
        let points = vec![
            key(0.0, 0.0, Easing::Linear),
            key(2.0, 10.0, Easing::Linear),
        ];
        assert_eq!(sample_keyframes(&points, 1.0), Some(5.0));
        assert_eq!(sample_keyframes(&points, -1.0), Some(0.0));
        assert_eq!(sample_keyframes(&points, 3.0), Some(10.0));
    }

    #[test]
    fn bezier_keyframes_hit_endpoints_and_stay_monotonic() {
        let mut first = key(0.0, 0.0, Easing::Linear);
        first.bezier = None;
        let mut second = key(2.0, 10.0, Easing::Bezier);
        second.bezier = Some([0.25, 0.1, 0.25, 1.0]);
        let points = vec![first, second];
        assert_eq!(sample_keyframes(&points, 0.0), Some(0.0));
        assert_eq!(sample_keyframes(&points, 2.0), Some(10.0));
        let mut previous = -1.0;
        for step in 0..=20 {
            let value = sample_keyframes(&points, step as f64 / 10.0).unwrap();
            assert!(value >= previous);
            assert!((0.0..=10.0).contains(&value));
            previous = value;
        }
    }

    #[test]
    fn hold_keeps_previous_value() {
        let points = vec![key(0.0, 2.0, Easing::Linear), key(2.0, 10.0, Easing::Hold)];
        assert_eq!(sample_keyframes(&points, 1.5), Some(2.0));
    }
}
