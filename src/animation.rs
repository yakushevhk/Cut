use crate::model::{Clip, Easing, Keyframe};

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
            let t = ease(linear.clamp(0.0, 1.0), right.easing);
            return Some(left.value + (right.value - left.value) * t);
        }
    }
    Some(points[points.len() - 1].value)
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
        let eased = match right.easing {
            Easing::Linear => u.clone(),
            Easing::Hold => "0".to_string(),
            Easing::EaseIn => format!("({u})*({u})*({u})"),
            Easing::EaseOut => format!("(1-pow(1-({u}),3))"),
            Easing::EaseInOut => {
                format!("if(lt(({u}),0.5),4*({u})*({u})*({u}),1-pow(-2*({u})+2,3)/2)")
            }
        };
        let segment = if right.easing == Easing::Hold {
            format_number(left.value)
        } else {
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

pub fn master_volume_filter(project: &crate::model::Project) -> Option<String> {
    let track = project
        .master_keyframes
        .iter()
        .find(|track| track.property == "master.volume" && !track.points.is_empty())?;
    let expression = ffmpeg_keyframe_track_expression(track, project.master_volume, 0.0, "t");
    Some(format!("volume='{}':eval=frame", expression))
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
    }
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
    fn hold_keeps_previous_value() {
        let points = vec![key(0.0, 2.0, Easing::Linear), key(2.0, 10.0, Easing::Hold)];
        assert_eq!(sample_keyframes(&points, 1.5), Some(2.0));
    }
}
