//! Multicam audio synchronization: decode both angles' audio at a coarse
//! rate and cross-correlate to estimate the recording offset, so clips shot
//! simultaneously can be aligned on the timeline automatically.

use std::process::{Command as ProcessCommand, Stdio};

fn decode_mono_samples(
    path: &str,
    start: f64,
    duration: f64,
    sample_rate: u32,
) -> Result<Vec<i16>, String> {
    let output = ProcessCommand::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            &format!("{start:.6}"),
            "-t",
            &format!("{duration:.6}"),
            "-i",
            path,
            "-vn",
            "-ac",
            "1",
            "-ar",
            &sample_rate.to_string(),
            "-f",
            "s16le",
            "pipe:1",
        ])
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(output
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|bytes| i16::from_le_bytes(*bytes))
        .collect())
}

pub fn estimate_audio_delay(
    reference_path: &str,
    reference_start: f64,
    target_path: &str,
    target_start: f64,
    duration: f64,
) -> Result<f64, String> {
    let sample_rate = 1000usize;
    let reference = decode_mono_samples(
        reference_path,
        reference_start,
        duration,
        sample_rate as u32,
    )?;
    let target = decode_mono_samples(target_path, target_start, duration, sample_rate as u32)?;
    if reference.len() < sample_rate || target.len() < sample_rate {
        return Err("not enough audio samples for synchronization".into());
    }
    let maximum_lag = (5 * sample_rate)
        .min(reference.len() / 2)
        .min(target.len() / 2);
    let mut best_lag = 0isize;
    let mut best_correlation = 0.0f64;
    for lag in -(maximum_lag as isize)..=(maximum_lag as isize) {
        let (reference_offset, target_offset) = if lag >= 0 {
            (0usize, lag as usize)
        } else {
            ((-lag) as usize, 0usize)
        };
        let length = (reference.len() - reference_offset).min(target.len() - target_offset);
        if length < sample_rate / 2 {
            continue;
        }
        let mut dot = 0.0f64;
        let mut reference_energy = 0.0f64;
        let mut target_energy = 0.0f64;
        for index in 0..length {
            let left = f64::from(reference[reference_offset + index]);
            let right = f64::from(target[target_offset + index]);
            dot += left * right;
            reference_energy += left * left;
            target_energy += right * right;
        }
        let correlation = dot / (reference_energy * target_energy).sqrt().max(1.0);
        if correlation > best_correlation {
            best_correlation = correlation;
            best_lag = lag;
        }
    }
    if best_correlation < 0.12 {
        return Err(format!(
            "audio waveforms do not correlate strongly (best correlation {best_correlation:.2})"
        ));
    }
    Ok(best_lag as f64 / sample_rate as f64)
}
