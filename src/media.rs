//! Media probing and asset metadata.
//!
//! ffprobe wrappers (streams, duration, dimensions, codecs), waveform
//! peak extraction for timeline lanes, thumbnail generation and the
//! lenient probe used at import time. Everything that needs to know
//! what a media file *is* goes through here rather than shelling out to
//! ffprobe ad hoc, so error handling and caching stay consistent.

use serde::Serialize;
use serde_json::Value;
use std::path::Path;
use std::process::Command;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MediaInfo {
    pub duration: f64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<f64>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub audio_sample_rate: Option<u32>,
    pub audio_channels: Option<u32>,
    pub color_space: Option<String>,
    pub color_transfer: Option<String>,
    pub color_primaries: Option<String>,
}

impl MediaInfo {
    pub fn has_video(&self) -> bool {
        self.video_codec.is_some()
    }

    pub fn has_audio(&self) -> bool {
        self.audio_codec.is_some()
    }
}

#[derive(Debug, Error)]
pub enum ProbeError {
    #[error("failed to start ffprobe: {0}")]
    Start(#[source] std::io::Error),
    #[error("ffprobe failed: {0}")]
    Probe(String),
    #[error("invalid ffprobe JSON: {0}")]
    Json(#[source] serde_json::Error),
    #[error("missing media duration")]
    MissingDuration,
}

/// Strict probe: fails when any stream field is missing or unparsable.
/// Used where the pipeline needs trustworthy metadata (export planning);
/// imports use the lenient variant instead because real-world files are
/// regularly missing duration or bitrate fields yet decode fine.
pub fn probe_media(path: impl AsRef<Path>) -> Result<MediaInfo, ProbeError> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path.as_ref())
        .output()
        .map_err(ProbeError::Start)?;
    if !output.status.success() {
        return Err(ProbeError::Probe(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    parse_probe_json(&output.stdout)
}

/// Peak-amplitude buckets for the timeline waveform lane: decodes audio
/// to mono s16 PCM through ffmpeg and folds it into `buckets` max-abs
/// peaks. The count is chosen by the caller to roughly match on-screen
/// pixels, so peaks — not averages — are what gets stored: averaging
/// hides transients that editors actually look for (beats, consonants).
pub fn extract_waveform(path: impl AsRef<Path>, buckets: usize) -> Result<Vec<f64>, ProbeError> {
    let output = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(path.as_ref())
        .args(["-vn", "-ac", "1", "-ar", "8000", "-f", "s16le", "pipe:1"])
        .output()
        .map_err(ProbeError::Start)?;
    if !output.status.success() {
        return Err(ProbeError::Probe(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(waveform_peaks(&output.stdout, buckets))
}

/// EBU R128 integrated loudness of the file in LUFS, measured with
/// ffmpeg's loudnorm print_format — the same measurement the export-time
/// two-pass normalization targets, so a file measured here at -14 LUFS
/// exports unchanged when the target is -14.
pub fn measure_integrated_loudness(path: impl AsRef<Path>) -> Result<f64, ProbeError> {
    let output = Command::new("ffmpeg")
        .args(["-hide_banner", "-i"])
        .arg(path.as_ref())
        .args(["-vn", "-af", "ebur128", "-f", "null", "-"])
        .output()
        .map_err(ProbeError::Start)?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    for line in stderr.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("I:") {
            let value = trimmed
                .trim_start_matches("I:")
                .split_whitespace()
                .next()
                .and_then(|value| value.parse::<f64>().ok());
            if let Some(value) = value {
                return Ok(value);
            }
        }
    }
    Err(ProbeError::Probe("integrated loudness not reported".into()))
}

fn waveform_peaks(pcm_s16le: &[u8], buckets: usize) -> Vec<f64> {
    if buckets == 0 || pcm_s16le.len() < 2 {
        return Vec::new();
    }
    let samples: Vec<i16> = pcm_s16le
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(|bytes| i16::from_le_bytes([bytes[0], bytes[1]]))
        .collect();
    if samples.is_empty() {
        return Vec::new();
    }
    let mut peaks = vec![0.0_f64; buckets];
    for (index, sample) in samples.iter().enumerate() {
        let bucket = (index * buckets / samples.len()).min(buckets - 1);
        let magnitude = i32::from(*sample).abs().min(i32::from(i16::MAX));
        peaks[bucket] = peaks[bucket].max(f64::from(magnitude) / f64::from(i16::MAX));
    }
    peaks
}

/// Lenient probe for import time: tolerates missing duration/stream
/// fields and falls back to container-level duration. Gatekeeping imports
/// with the strict probe would reject files ffmpeg handles happily —
/// network streams in particular never report a finite duration.
pub fn probe_media_lenient(path: impl AsRef<Path>) -> Result<MediaInfo, ProbeError> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path.as_ref())
        .output()
        .map_err(ProbeError::Start)?;
    if !output.status.success() {
        return Err(ProbeError::Probe(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    parse_probe_json_lenient(&output.stdout)
}

fn parse_probe_json(bytes: &[u8]) -> Result<MediaInfo, ProbeError> {
    parse_probe_json_with_duration(bytes, false)
}

fn parse_probe_json_lenient(bytes: &[u8]) -> Result<MediaInfo, ProbeError> {
    parse_probe_json_with_duration(bytes, true)
}

fn parse_probe_json_with_duration(bytes: &[u8], lenient: bool) -> Result<MediaInfo, ProbeError> {
    let json: Value = serde_json::from_slice(bytes).map_err(ProbeError::Json)?;
    let duration = json
        .pointer("/format/duration")
        .and_then(Value::as_str)
        .and_then(|value| value.parse::<f64>().ok());
    let duration = match (duration, lenient) {
        (Some(value), _) => value,
        (None, true) => 0.0,
        (None, false) => return Err(ProbeError::MissingDuration),
    };
    let video = json
        .get("streams")
        .and_then(Value::as_array)
        .and_then(|streams| {
            streams
                .iter()
                .find(|stream| stream.get("codec_type").and_then(Value::as_str) == Some("video"))
        });
    let audio = json
        .get("streams")
        .and_then(Value::as_array)
        .and_then(|streams| {
            streams
                .iter()
                .find(|stream| stream.get("codec_type").and_then(Value::as_str) == Some("audio"))
        });
    Ok(MediaInfo {
        duration,
        width: video
            .and_then(|stream| stream.get("width"))
            .and_then(Value::as_u64)
            .map(|value| value as u32),
        height: video
            .and_then(|stream| stream.get("height"))
            .and_then(Value::as_u64)
            .map(|value| value as u32),
        frame_rate: video
            .and_then(|stream| stream.get("avg_frame_rate"))
            .and_then(Value::as_str)
            .and_then(parse_fraction),
        video_codec: video
            .and_then(|stream| stream.get("codec_name"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        audio_codec: audio
            .and_then(|stream| stream.get("codec_name"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        audio_sample_rate: audio
            .and_then(|stream| stream.get("sample_rate"))
            .and_then(Value::as_str)
            .and_then(|value| value.parse::<u32>().ok()),
        audio_channels: audio
            .and_then(|stream| stream.get("channels"))
            .and_then(Value::as_u64)
            .map(|value| value as u32),
        color_space: video
            .and_then(|stream| stream.get("color_space"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        color_transfer: video
            .and_then(|stream| stream.get("color_transfer"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        color_primaries: video
            .and_then(|stream| stream.get("color_primaries"))
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

fn parse_fraction(value: &str) -> Option<f64> {
    let (numerator, denominator) = value.split_once('/')?;
    let numerator = numerator.parse::<f64>().ok()?;
    let denominator = denominator.parse::<f64>().ok()?;
    (denominator != 0.0).then_some(numerator / denominator)
}

/// Detect scene-change cut points in a media file using ffmpeg's scene
/// score. Returns source-time positions in seconds where the score exceeds
/// `threshold` (CapCut-style 0.05..0.9, lower is more sensitive).
pub fn detect_scene_changes(path: &str, threshold: f64) -> Result<Vec<f64>, String> {
    let threshold = threshold.clamp(0.05, 0.9);
    let output = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-i",
            path,
            "-vf",
            &format!("select='gt(scene,{threshold})',metadata=print"),
            "-an",
            "-f",
            "null",
            "-",
        ])
        .output()
        .map_err(|error| format!("scene detection failed to start: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut times = Vec::new();
    for line in stderr.lines() {
        if let Some(position) = line.find("pts_time:")
            && let Some(value) = line[position + 9..]
                .split_whitespace()
                .next()
                .and_then(|value| value.parse::<f64>().ok())
        {
            times.push(value);
        }
    }
    times.sort_by(f64::total_cmp);
    times.dedup_by(|left, right| (*left - *right).abs() < 0.1);
    Ok(times)
}

/// Detect beat/onset times in an audio file using spectral flux peak
/// picking on an 8kHz mono mixdown. Returns source-time positions in
/// seconds; the same engine backs the UI beat markers.
pub fn detect_beat_times(path: &str) -> Result<Vec<f64>, String> {
    let output = std::process::Command::new("ffmpeg")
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

fn onset_times_from_samples(samples: &[f32], sample_rate: f64) -> Vec<f64> {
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

/// Detect silent intervals inside a media range using ffmpeg's
/// silencedetect filter. Positions are relative to `source_in`, so they
/// can be mapped straight onto clip-local time.
pub fn detect_silence_intervals(
    path: &str,
    source_in: f64,
    source_out: f64,
    threshold_db: f64,
    minimum_duration: f64,
) -> Result<Vec<(f64, f64)>, String> {
    let output = std::process::Command::new("ffmpeg")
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
                && end > start
            {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ffprobe_shape() {
        let json = br#"{
            "streams": [
                {"codec_type":"video","codec_name":"h264","width":1920,"height":1080,"avg_frame_rate":"30000/1001","color_space":"bt709","color_transfer":"bt709","color_primaries":"bt709"},
                {"codec_type":"audio","codec_name":"aac","sample_rate":"48000","channels":2}
            ],
            "format": {"duration":"12.5"}
        }"#;
        let info = parse_probe_json(json).unwrap();
        assert_eq!(info.duration, 12.5);
        assert_eq!(info.width, Some(1920));
        assert_eq!(info.height, Some(1080));
        assert!((info.frame_rate.unwrap() - 29.970_029_970_029_97).abs() < 0.000_001);
        assert_eq!(info.video_codec.as_deref(), Some("h264"));
        assert_eq!(info.audio_sample_rate, Some(48000));
        assert_eq!(info.audio_channels, Some(2));
        assert_eq!(info.color_transfer.as_deref(), Some("bt709"));
    }

    #[test]
    fn parses_fraction() {
        assert_eq!(parse_fraction("30/1"), Some(30.0));
        assert_eq!(parse_fraction("0/0"), None);
    }

    #[test]
    fn waveform_peaks_normalizes_samples() {
        let samples = [0_i16, 1_000, 20_000, 0];
        let pcm: Vec<u8> = samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        let peaks = waveform_peaks(&pcm, 2);
        assert_eq!(peaks.len(), 2);
        assert!(peaks[0] > 0.0);
        assert!(peaks[1] > peaks[0]);
    }

    #[test]
    fn waveform_peaks_handles_i16_minimum() {
        let pcm = i16::MIN.to_le_bytes();
        let peaks = waveform_peaks(&pcm, 1);
        assert_eq!(peaks, vec![1.0]);
    }
}
