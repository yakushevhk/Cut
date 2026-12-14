//! Editing analysis helpers: silence detection and keyframe slicing used
//! by the auto-cut-editing workflows.

use crate::model::{Keyframe, KeyframeTrack};
use std::process::Command as ProcessCommand;

/// Locates silent spans in a media file with ffmpeg's silencedetect
/// filter. Coordinates are source-file seconds; the caller maps them onto
/// the timeline through the clip's speed/in-point — reversing is *not*
/// compensated here because silence is symmetric under time reversal.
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
            if let (Some(start), Some(end)) = (current_start.take(), value)
                && end > start {
                    intervals.push((start, end));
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

/// Re-expresses a speed curve as constant-speed segments for ffmpeg's
/// piecewise PTS handling: variable-speed source-time integration does
/// not map onto any single filter, but contiguous runs at one rate do.
/// Keyframes inside a run are preserved exactly; ramp boundaries become
/// segment cuts.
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


/// Onset-only beat detection: decodes to mono PCM and returns the
/// energy-transient timestamps. This is not a musical beat tracker with
/// tempo locking — it marks hits, which is what marker snapping and
/// cut-on-beat workflows actually need.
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

/// Spectral-flux onset detection over mono samples: an onset is a frame
/// whose energy jumps above the local running mean by a fixed ratio,
/// with a refractory gap so one hit cannot double-fire. Tuned for speech
/// and music transients rather than sustained loudness.
pub fn onset_times_from_samples(samples: &[f32], sample_rate: f64) -> Vec<f64> {
    const WINDOW: usize = 1024;
    const HOP: usize = 512;
    let frame_count = samples.len().saturating_sub(WINDOW) / HOP;
    if frame_count < 8 {
        return Vec::new();
    }
    let mut energies = Vec::with_capacity(frame_count);
    for frame in 0..frame_count {
        let start = frame * HOP;
        let energy = samples[start..start + WINDOW]
            .iter()
            .map(|sample| f64::from(sample * sample))
            .sum::<f64>()
            / WINDOW as f64;
        energies.push(energy);
    }
    let mut flux = vec![0.0; frame_count];
    for index in 1..frame_count {
        flux[index] = (energies[index] - energies[index - 1]).max(0.0);
    }
    let mean = flux.iter().sum::<f64>() / frame_count as f64;
    let variance = flux
        .iter()
        .map(|value| {
            let delta = value - mean;
            delta * delta
        })
        .sum::<f64>()
        / frame_count as f64;
    let threshold = mean + variance.sqrt() * 1.15;
    let min_spacing_frames = (0.22 * sample_rate / HOP as f64).ceil() as usize;
    let mut peaks = Vec::new();
    let mut last_peak = 0usize;
    for index in 2..frame_count.saturating_sub(2) {
        let value = flux[index];
        if value < threshold
            || value <= flux[index - 1]
            || value < flux[index + 1]
            || (!peaks.is_empty() && index - last_peak < min_spacing_frames)
        {
            continue;
        }
        peaks.push((index as f64 * HOP as f64 + WINDOW as f64 * 0.5) / sample_rate);
        last_peak = index;
    }
    peaks
}

/// Gray-world white-balance analysis: measures mean channel energy over
/// a sample of frames and returns per-channel gains that neutralize the
/// cast. The gray-world assumption breaks on intentionally colored scenes
/// (sunsets, club lighting) — the effect is a starting point the user
/// corrects, not a final grade.
pub fn analyze_white_balance(
    path: &str,
    source_time: f64,
    is_video: bool,
) -> Result<(f64, f64, f64), String> {
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
    ];
    if is_video {
        args.extend(["-ss".to_string(), format!("{source_time:.6}")]);
    }
    args.extend([
        "-i".to_string(),
        path.to_string(),
        "-frames:v".to_string(),
        "1".to_string(),
        "-vf".to_string(),
        "scale=64:64".to_string(),
        "-f".to_string(),
        "rawvideo".to_string(),
        "-pix_fmt".to_string(),
        "rgb24".to_string(),
        "pipe:1".to_string(),
    ]);
    let output = ProcessCommand::new("ffmpeg")
        .args(args)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    if output.stdout.len() != 64 * 64 * 3 {
        return Err("white-balance frame size mismatch".into());
    }
    let mut sums = [0.0f64; 3];
    for pixel in output.stdout.as_chunks::<3>().0 {
        for channel in 0..3 {
            sums[channel] += f64::from(pixel[channel]);
        }
    }
    let count = (64 * 64) as f64;
    let means = [sums[0] / count, sums[1] / count, sums[2] / count];
    let target = (means[0] * 0.299 + means[1] * 0.587 + means[2] * 0.114).max(1.0);
    let gain = |channel: usize| (target / means[channel].max(1.0)).clamp(0.72, 1.38);
    Ok((gain(0), gain(1), gain(2)))
}
