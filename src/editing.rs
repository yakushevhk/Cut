//! Editing analysis helpers: silence detection and keyframe slicing used
//! by the auto-cut-editing workflows.

use crate::model::{Keyframe, KeyframeTrack};
use std::process::{Command as ProcessCommand, Stdio};

pub fn detect_silence_intervals(
    path: &str,
    source_in: f64,
    source_out: f64,
    threshold_db: f64,
    minimum_duration: f64,
) -> Result<Vec<(f64, f64)>, String> {
    let output = ProcessCommand::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "info",
            "-i",
            path,
            "-af",
            &format!(
                "atrim=start={source_in:.6}:end={source_out:.6},asetpts=PTS-STARTPTS,silencedetect=noise={threshold_db:.1}dB:d={minimum_duration:.3}"
            ),
            "-f",
            "null",
            "-",
        ])
        .output()
        .map_err(|error| error.to_string())?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut intervals = Vec::new();
    let mut current_start: Option<f64> = None;
    for line in stderr.lines() {
        if let Some(position) = line.find("silence_start:") {
            let value = line[position + "silence_start:".len()..]
                .split_whitespace()
                .next()
                .and_then(|value| value.parse::<f64>().ok());
            current_start = value;
        } else if let Some(position) = line.find("silence_end:") {
            let value = line[position + "silence_end:".len()..]
                .split_whitespace()
                .next()
                .and_then(|value| value.parse::<f64>().ok());
            if let (Some(start), Some(end)) = (current_start.take(), value) {
                if end > start {
                    intervals.push((start, end));
                }
            }
        }
    }
    if !output.status.success() {
        return Err(stderr.trim().to_owned());
    }
    if let Some(start) = current_start {
        intervals.push((start, source_out - source_in));
    }
    Ok(intervals)
}

pub fn slice_constant_speed_keyframes(
    tracks: &[KeyframeTrack],
    source_start: f64,
    source_end: f64,
    speed: f64,
) -> Vec<KeyframeTrack> {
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
                        .then(|| Keyframe {
                            time: ((source_time - source_start) / speed).max(0.0),
                            value: point.value,
                            easing: point.easing,
                            bezier: point.bezier,
                        })
                })
                .collect::<Vec<_>>();
            (!points.is_empty()).then(|| KeyframeTrack {
                property: track.property.clone(),
                points,
            })
        })
        .collect()
}


pub fn detect_beat_times(path: &str) -> Result<Vec<f64>, String> {
    let output = ProcessCommand::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            path,
            "-vn",
            "-ac",
            "1",
            "-ar",
            "8000",
            "-f",
            "f32le",
            "pipe:1",
        ])
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    if output.stdout.len() < 4096 {
        return Err("not enough audio samples for beat detection".into());
    }
    let (chunks, _) = output.stdout.as_chunks::<4>();
    let samples = chunks
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect::<Vec<_>>();
    Ok(onset_times_from_samples(&samples, 8000.0))
}
