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
