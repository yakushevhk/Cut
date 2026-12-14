//! Project audio mix rendering.
//!
//! Builds the full multitrack audio mixdown (clip gains, fades,
//! keyframed volume/pan automation, track and master automation,
//! sidechain ducking, per-clip effect chains) into a single wav through
//! the FFmpeg filter graph. The result is cached keyed by a revision
//! hash of everything that affects the mix, so scrubbing and playback
//! reuse one render until any audio-relevant edit invalidates it.

use crate::animation::{
    clip_pan_volume_expressions, clip_volume_expression, master_volume_filter, sample_keyframes,
};
use crate::media::probe_media;
use crate::model::{AssetType, Clip, EffectKind, Project, TrackKind};
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AudioRenderError {
    #[error("failed to create audio cache directory: {0}")]
    CacheDirectory(std::io::Error),
    #[error("failed to start ffmpeg: {0}")]
    Spawn(std::io::Error),
    #[error("ffmpeg audio mix failed: {0}")]
    Ffmpeg(String),
}

/// Content hash of everything that affects the audio mix: clip timing,
/// volumes, automation curves, track settings. The playback cache keys
/// on it — any edit invalidates the rendered mix exactly once, and undo
/// back to a prior state reuses the prior mix because the hash matches.
pub fn project_revision(project: &Project) -> u64 {
    let serialized = serde_json::to_vec(project).unwrap_or_default();
    let mut hasher = DefaultHasher::new();
    serialized.hash(&mut hasher);
    hasher.finish()
}

/// Cache-format version: bump when the mix pipeline changes so stale mixes
/// rendered with older filter construction never survive a binary update.
const AUDIO_CACHE_VERSION: u64 = 2;

pub fn audio_cache_path(project: &Project, cache_dir: impl AsRef<Path>) -> PathBuf {
    cache_dir.as_ref().join(format!(
        "audio-{:016x}.wav",
        project_revision(project) ^ (AUDIO_CACHE_VERSION.wrapping_mul(0x9e37_79b9_7f4a_7c15))
    ))
}

fn audio_effect_instance_name(effect: &crate::model::Effect) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in effect.id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("afx{hash:x}")
}

fn keyframed_asendcmd_multi_prefix(
    clip: &Clip,
    effect: &crate::model::Effect,
    effect_name: &str,
    specs: &[(&str, &str, f64, f64, f64)],
    filter_name: &str,
) -> Option<(String, String)> {
    let animated_specs: Vec<_> = specs
        .iter()
        .filter(|(parameter, _, _, _, _)| {
            let property = format!("effect.{effect_name}.{parameter}");
            clip.keyframes
                .iter()
                .any(|track| track.property == property && track.points.len() > 1)
        })
        .collect();
    if animated_specs.is_empty() {
        return None;
    }
    let instance = audio_effect_instance_name(effect);
    let target = format!("{filter_name}@{instance}");
    let duration = clip.duration.max(0.001);
    let step = (1.0_f64 / 30.0).max(duration / 240.0);
    let steps = (duration / step).ceil().max(1.0) as usize;
    let mut commands = String::new();
    for index in 0..=steps {
        let start = index as f64 * step;
        let end = ((index + 1) as f64 * step).min(duration.max(step));
        let mut interval = Vec::new();
        for (parameter, command_parameter, default, minimum, maximum) in &animated_specs {
            let property = format!("effect.{effect_name}.{parameter}");
            let Some(track) = clip
                .keyframes
                .iter()
                .find(|track| track.property == property)
            else {
                continue;
            };
            let mut value = sample_keyframes(&track.points, start.min(duration))
                .unwrap_or_else(|| number_param(&effect.params, parameter, *default))
                .clamp(*minimum, *maximum);
            if *command_parameter == "pitch" {
                value = 2.0_f64.powf(value / 12.0);
            }
            interval.push(format!(
                "[enter] {target} {command_parameter} {}",
                format_number(value)
            ));
        }
        if !interval.is_empty() {
            commands.push_str(&format!(
                "{}-{} {};",
                format_number(start),
                format_number(end.max(start + 0.000_001)),
                interval.join(",")
            ));
        }
    }
    Some((format!("asendcmd='{commands}',"), instance))
}

pub(crate) fn audio_effect_filter_chain(clip: &Clip) -> Vec<String> {
    let mut filters = Vec::new();
    for effect in clip.effects.iter().filter(|effect| effect.enabled) {
        match effect.kind {
            EffectKind::Echo => {
                let delay = number_param(&effect.params, "delay", 120.0).clamp(1.0, 5000.0);
                let decay = number_param(&effect.params, "decay", 0.35).clamp(0.0, 0.95);
                // feedback-style echo: repeating decaying taps until inaudible,
                // not a single FIR repeat — NLE users expect the classic tail
                let mut delays = Vec::new();
                let mut decays = Vec::new();
                let mut tap_decay = decay;
                let mut tap = 1;
                while tap_decay > 0.02 && tap <= 12 {
                    delays.push(format_number(delay * tap as f64));
                    decays.push(format_number(tap_decay));
                    tap_decay *= decay;
                    tap += 1;
                }
                if delays.is_empty() {
                    delays.push(format_number(delay));
                    decays.push(format_number(decay.max(0.02)));
                }
                filters.push(format!(
                    "aecho=0.8:0.88:{}:{}",
                    delays.join("|"),
                    decays.join("|")
                ));
            }
            EffectKind::Compressor => {
                let threshold = number_param(&effect.params, "threshold", 0.3).clamp(0.01, 1.0);
                let ratio = number_param(&effect.params, "ratio", 4.0).clamp(1.0, 20.0);
                let attack = number_param(&effect.params, "attack", 20.0).clamp(0.01, 2000.0);
                let release = number_param(&effect.params, "release", 250.0).clamp(0.01, 9000.0);
                let specs = [
                    ("threshold", "threshold", 0.3, 0.01, 1.0),
                    ("ratio", "ratio", 4.0, 1.0, 20.0),
                    ("attack", "attack", 20.0, 0.01, 2000.0),
                    ("release", "release", 250.0, 0.01, 9000.0),
                ];
                let (sendcmd, instance) = keyframed_asendcmd_multi_prefix(
                    clip,
                    effect,
                    "compressor",
                    &specs,
                    "acompressor",
                )
                .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                .unwrap_or_default();
                filters.push(format!(
                    "{sendcmd}acompressor{instance}=threshold={}:ratio={}:attack={}:release={}",
                    format_number(threshold),
                    format_number(ratio),
                    format_number(attack),
                    format_number(release)
                ));
            }
            EffectKind::Bass => {
                // gain defaults to a clearly audible boost: an effect added
                // from the palette that changes nothing reads as broken
                let gain = number_param(&effect.params, "gain", 6.0).clamp(-24.0, 24.0);
                let frequency = number_param(&effect.params, "frequency", 100.0).clamp(20.0, 500.0);
                let specs = [
                    ("gain", "g", 0.0, -24.0, 24.0),
                    ("frequency", "f", 100.0, 20.0, 500.0),
                ];
                let (sendcmd, instance) =
                    keyframed_asendcmd_multi_prefix(clip, effect, "bass", &specs, "bass")
                        .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                        .unwrap_or_default();
                filters.push(format!(
                    "{sendcmd}bass{instance}=g={}:f={}",
                    format_number(gain),
                    format_number(frequency)
                ));
            }
            EffectKind::Treble => {
                let gain = number_param(&effect.params, "gain", 4.0).clamp(-24.0, 24.0);
                let frequency =
                    number_param(&effect.params, "frequency", 3000.0).clamp(1000.0, 12000.0);
                let specs = [
                    ("gain", "g", 0.0, -24.0, 24.0),
                    ("frequency", "f", 3000.0, 1000.0, 12000.0),
                ];
                let (sendcmd, instance) =
                    keyframed_asendcmd_multi_prefix(clip, effect, "treble", &specs, "treble")
                        .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                        .unwrap_or_default();
                filters.push(format!(
                    "{sendcmd}treble{instance}=g={}:f={}",
                    format_number(gain),
                    format_number(frequency)
                ));
            }
            EffectKind::NoiseReduction => {
                let amount = number_param(&effect.params, "amount", 12.0).clamp(1.0, 97.0);
                let specs = [("amount", "nr", 12.0, 1.0, 97.0)];
                let (sendcmd, instance) = keyframed_asendcmd_multi_prefix(
                    clip,
                    effect,
                    "noise_reduction",
                    &specs,
                    "afftdn",
                )
                .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                .unwrap_or_default();
                filters.push(format!(
                    "{sendcmd}afftdn{instance}=nr={}",
                    format_number(amount)
                ));
            }
            EffectKind::PitchShift => {
                let semitones = number_param(&effect.params, "semitones", 2.0).clamp(-24.0, 24.0);
                let ratio = 2.0_f64.powf(semitones / 12.0);
                let specs = [("semitones", "pitch", 0.0, -24.0, 24.0)];
                let (sendcmd, instance) = keyframed_asendcmd_multi_prefix(
                    clip,
                    effect,
                    "pitch_shift",
                    &specs,
                    "rubberband",
                )
                .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                .unwrap_or_default();
                filters.push(format!(
                    "{sendcmd}rubberband{instance}=pitch={}:formant=preserved",
                    format_number(ratio)
                ));
            }
            EffectKind::Reverb => {
                let room = number_param(&effect.params, "room", 0.45).clamp(0.0, 1.0);
                let wet = number_param(&effect.params, "wet", 0.3).clamp(0.0, 1.0);
                let first = 35.0 + room * 90.0;
                let second = first * 1.7;
                let third = first * 2.6;
                let decay = (0.18 + room * 0.45).min(0.9);
                filters.push(format!(
                    "aecho={}:{}:{}|{}|{}:{}|{}|{}",
                    format_number(1.0 - wet * 0.45),
                    format_number(wet.max(0.05)),
                    format_number(first),
                    format_number(second),
                    format_number(third),
                    format_number(decay),
                    format_number(decay * 0.65),
                    format_number(decay * 0.42)
                ));
            }
            EffectKind::Amplify => {
                let gain = number_param(&effect.params, "gain", f64::NAN);
                let gain = if gain.is_nan() {
                    number_param(&effect.params, "factor", 1.5)
                } else {
                    gain
                }
                .clamp(0.01, 100.0);
                filters.push(format!("volume={}", format_number(gain)));
            }
            EffectKind::NoiseGate => {
                let threshold = number_param(&effect.params, "threshold", 0.02).clamp(0.0001, 1.0);
                let attack = number_param(&effect.params, "attack", 12.0).clamp(0.01, 2000.0);
                let release = number_param(&effect.params, "release", 120.0).clamp(0.01, 9000.0);
                let specs = [
                    ("threshold", "threshold", 0.02, 0.0001, 1.0),
                    ("attack", "attack", 12.0, 0.01, 2000.0),
                    ("release", "release", 120.0, 0.01, 9000.0),
                ];
                let (sendcmd, instance) =
                    keyframed_asendcmd_multi_prefix(clip, effect, "noise_gate", &specs, "agate")
                        .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                        .unwrap_or_default();
                filters.push(format!(
                    "{sendcmd}agate{instance}=threshold={}:attack={}:release={}:ratio=8:knee=6",
                    format_number(threshold),
                    format_number(attack),
                    format_number(release)
                ));
            }
            EffectKind::Deesser => {
                let intensity = number_param(&effect.params, "intensity", 0.45).clamp(0.0, 1.0);
                let frequency =
                    number_param(&effect.params, "frequency", 6000.0).clamp(2500.0, 12000.0);
                filters.push(format!(
                    "deesser=i={}:f={}",
                    format_number(intensity),
                    format_number((frequency / 12000.0).clamp(0.1, 1.0))
                ));
            }
            EffectKind::VoiceEnhance => {
                let amount = number_param(&effect.params, "amount", 0.6).clamp(0.0, 1.0);
                let presence = 1.5 + amount * 5.0;
                filters.push("highpass=f=70".into());
                filters.push("lowpass=f=14500".into());
                filters.push(format!(
                    "equalizer=f=2800:t=q:w=1.1:g={}",
                    format_number(presence)
                ));
                filters.push(format!(
                    "acompressor=threshold=0.22:ratio={}:attack=12:release=180",
                    format_number(1.8 + amount * 4.2)
                ));
            }
            EffectKind::Chorus => {
                let depth = number_param(&effect.params, "depth", 0.4).clamp(0.05, 1.0);
                let speed = number_param(&effect.params, "speed", 0.6).clamp(0.1, 4.0);
                filters.push(format!(
                    "chorus=0.7:0.8:45|62:0.32|0.24:{}|{}:{}|{}",
                    format_number(speed),
                    format_number(speed * 1.7),
                    format_number(depth * 2.0),
                    format_number(depth)
                ));
            }
            EffectKind::Flanger => {
                let depth = number_param(&effect.params, "depth", 2.0).clamp(0.0, 10.0);
                let speed = number_param(&effect.params, "speed", 0.5).clamp(0.1, 10.0);
                let feedback = number_param(&effect.params, "feedback", 35.0).clamp(-95.0, 95.0);
                filters.push(format!(
                    "flanger=delay=1:depth={}:regen={}:width=70:speed={}",
                    format_number(depth),
                    format_number(feedback),
                    format_number(speed)
                ));
            }
            EffectKind::Tremolo => {
                let frequency = number_param(&effect.params, "frequency", 5.0).clamp(0.1, 30.0);
                let depth = number_param(&effect.params, "depth", 0.5).clamp(0.0, 1.0);
                filters.push(format!(
                    "tremolo=f={}:d={}",
                    format_number(frequency),
                    format_number(depth)
                ));
            }
            EffectKind::Vibrato => {
                let frequency = number_param(&effect.params, "frequency", 5.0).clamp(0.1, 30.0);
                let depth = number_param(&effect.params, "depth", 0.4).clamp(0.0, 1.0);
                filters.push(format!(
                    "vibrato=f={}:d={}",
                    format_number(frequency),
                    format_number(depth)
                ));
            }
            EffectKind::Distortion => {
                let specs = [
                    ("drive", "param", 1.5, 0.01, 3.0),
                    ("threshold", "threshold", 0.65, 0.01, 1.0),
                ];
                let (sendcmd, instance) = keyframed_asendcmd_multi_prefix(
                    clip,
                    effect,
                    "distortion",
                    &specs,
                    "asoftclip",
                )
                .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                .unwrap_or_default();
                let drive = number_param(&effect.params, "drive", 1.5).clamp(0.01, 3.0);
                let threshold = number_param(&effect.params, "threshold", 0.65).clamp(0.01, 1.0);
                filters.push(format!(
                    "{sendcmd}asoftclip{instance}=type=tanh:threshold={}:param={}:oversample=4",
                    format_number(threshold),
                    format_number(drive)
                ));
            }
            EffectKind::ChannelMapping => {
                // CapCut soundChannelMapping: pick which input channels feed
                // the stereo output — both/left/right/swap/mono.
                let mode = effect
                    .params
                    .get("mode")
                    .and_then(|value| value.as_str())
                    .unwrap_or("stereo");
                let pan = match mode {
                    "left" => "pan=stereo|c0=c0|c1=c0",
                    "right" => "pan=stereo|c0=c1|c1=c1",
                    "swap" => "pan=stereo|c0=c1|c1=c0",
                    "mono" => "pan=stereo|c0=0.5*c0+0.5*c1|c1=0.5*c0+0.5*c1",
                    "left_only" => "pan=stereo|c0=c0|c1=0*c1",
                    "right_only" => "pan=stereo|c0=0*c0|c1=c1",
                    _ => "",
                };
                if !pan.is_empty() {
                    filters.push(pan.to_string());
                }
            }
            EffectKind::VocalRemoval => {
                // Classic karaoke center cut: everything panned dead center
                // (typical lead vocals) cancels in the side-only difference.
                let amount = number_param(&effect.params, "amount", 1.0).clamp(0.0, 1.0);
                let mix = 1.0 - amount * 0.5;
                filters.push(format!(
                    "pan=stereo|c0={mix}*c0-{inv}*c1|c1={mix}*c1-{inv}*c0",
                    mix = format_number(mix),
                    inv = format_number(amount * 0.5)
                ));
            }
            EffectKind::VocalIsolation => {
                // Mid extraction: keeps only center-panned content.
                filters.push("pan=stereo|c0=0.5*c0+0.5*c1|c1=0.5*c0+0.5*c1".to_string());
            }
            EffectKind::AudioEcho => {
                let delay = number_param(&effect.params, "delay", 180.0).clamp(1.0, 5000.0);
                let decay = number_param(&effect.params, "decay", 0.4).clamp(0.0, 0.95);
                let wet = number_param(&effect.params, "wet", 0.5).clamp(0.0, 1.0);
                filters.push(format!(
                    "aecho=in_gain=0.8:out_gain={}:delays={}:decays={}",
                    format_number(0.6 + wet * 0.4),
                    format_number(delay),
                    format_number(decay)
                ));
            }
            EffectKind::Bitcrusher => {
                let bits = number_param(&effect.params, "bits", 6.0).clamp(1.0, 16.0);
                filters.push(format!(
                    "acrusher=level_in=1:level_out=1:bits={}:mode=log:aa=1",
                    format_number(bits)
                ));
            }
            EffectKind::ParametricEq => {
                let specs = [
                    ("frequency", "f", 1000.0, 20.0, 20000.0),
                    ("gain", "g", 0.0, -24.0, 24.0),
                    ("width", "width", 1.0, 0.1, 10.0),
                ];
                let (sendcmd, instance) = keyframed_asendcmd_multi_prefix(
                    clip,
                    effect,
                    "parametric_eq",
                    &specs,
                    "equalizer",
                )
                .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                .unwrap_or_default();
                let frequency =
                    number_param(&effect.params, "frequency", 1000.0).clamp(20.0, 20000.0);
                let gain = number_param(&effect.params, "gain", 6.0).clamp(-24.0, 24.0);
                let width = number_param(&effect.params, "width", 1.0).clamp(0.1, 10.0);
                filters.push(format!(
                    "{sendcmd}equalizer{instance}=f={}:width_type=q:width={}:g={}",
                    format_number(frequency),
                    format_number(width),
                    format_number(gain)
                ));
            }
            EffectKind::StereoWidth => {
                let specs = [
                    ("feedback", "feedback", 0.3, 0.0, 0.9),
                    ("crossfeed", "crossfeed", 0.3, 0.0, 0.8),
                    ("drymix", "drymix", 0.8, 0.0, 1.0),
                ];
                let (sendcmd, instance) = keyframed_asendcmd_multi_prefix(
                    clip,
                    effect,
                    "stereo_width",
                    &specs,
                    "stereowiden",
                )
                .map(|(prefix, instance)| (prefix, format!("@{instance}")))
                .unwrap_or_default();
                let delay = number_param(&effect.params, "delay", 20.0).clamp(1.0, 100.0);
                let feedback = number_param(&effect.params, "feedback", 0.3).clamp(0.0, 0.9);
                let crossfeed = number_param(&effect.params, "crossfeed", 0.3).clamp(0.0, 0.8);
                let drymix = number_param(&effect.params, "drymix", 0.8).clamp(0.0, 1.0);
                filters.push(format!(
                    "{sendcmd}stereowiden{instance}=delay={}:feedback={}:crossfeed={}:drymix={}",
                    format_number(delay),
                    format_number(feedback),
                    format_number(crossfeed),
                    format_number(drymix)
                ));
            }
            EffectKind::LoudnessNormalize => {
                filters.push("loudnorm=I=-16:TP=-1.5:LRA=11".into());
            }
            _ => {}
        }
    }
    filters
}

fn audio_fade_curve(params: &serde_json::Value) -> &'static str {
    const CURVES: &[&str] = &[
        "tri", "qsin", "esin", "hsin", "log", "ipar", "qua", "cub", "squ", "cbr", "par", "exp",
    ];
    let curve = params
        .get("curve")
        .and_then(|value| value.as_str())
        .unwrap_or("tri");
    CURVES
        .iter()
        .copied()
        .find(|candidate| *candidate == curve)
        .unwrap_or("tri")
}

pub(crate) fn clip_audio_filter_chain(clip: &Clip) -> String {
    let mut filters = vec!["aresample=48000,aformat=channel_layouts=stereo".to_string()];
    if clip.reverse {
        filters.push("areverse".into());
    }
    if (clip.speed - 1.0).abs() > 0.000_001 {
        if clip.maintain_pitch {
            let mut remaining = clip.speed;
            while remaining > 2.0 {
                filters.push("atempo=2.0".into());
                remaining /= 2.0;
            }
            while remaining < 0.5 {
                filters.push("atempo=0.5".into());
                remaining /= 0.5;
            }
            filters.push(format!("atempo={}", format_number(remaining)));
        } else {
            // tape-style: pitch follows the speed like OpenCut's resampling
            // path; rubberband with matching tempo and pitch scaling is the
            // clean implementation (plain asetpts rescaling does not repitch)
            filters.push(format!(
                "rubberband=tempo={0}:pitch={0}",
                format_number(clip.speed)
            ));
        }
    }
    if let Some(expression) = clip_volume_expression(clip) {
        filters.push(format!("volume='{}':eval=frame", expression));
    }
    let animated_pan = clip_pan_volume_expressions(clip);
    if animated_pan.is_none() && clip.pan.abs() > 0.000_001 {
        let left = 1.0 - clip.pan.max(0.0);
        let right = 1.0 + clip.pan.min(0.0);
        filters.push(format!(
            "pan=stereo|c0={}*c0|c1={}*c1",
            format_number(left),
            format_number(right)
        ));
    }
    filters.extend(audio_effect_filter_chain(clip));
    for effect in clip.effects.iter().filter(|effect| effect.enabled) {
        match effect.kind {
            EffectKind::FadeIn => {
                let duration =
                    number_param(&effect.params, "duration", 0.5).clamp(0.01, clip.duration);
                let curve = audio_fade_curve(&effect.params);
                filters.push(format!(
                    "afade=t=in:st=0:d={}:curve={curve}",
                    format_number(duration)
                ));
            }
            EffectKind::FadeOut => {
                let duration =
                    number_param(&effect.params, "duration", 0.5).clamp(0.01, clip.duration);
                let start = (clip.duration - duration).max(0.0);
                let curve = audio_fade_curve(&effect.params);
                filters.push(format!(
                    "afade=t=out:st={}:d={}:curve={curve}",
                    format_number(start),
                    format_number(duration)
                ));
            }
            _ => {}
        }
    }
    let Some((left, right)) = animated_pan else {
        return filters.join(",");
    };
    let head = filters[0].clone();
    let rest = filters[1..].join(",");
    let rest = if rest.is_empty() {
        String::new()
    } else {
        format!(",{rest}")
    };
    let mut tag = 0xcbf2_9ce4_8422_2325_u64;
    for byte in clip.id.as_bytes() {
        tag ^= u64::from(*byte);
        tag = tag.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let tag = format!("{tag:x}");
    format!(
        "{head},channelsplit=channel_layout=stereo[panl{tag}][panr{tag}];[panl{tag}]volume='{left}':eval=frame[panlv{tag}];[panr{tag}]volume='{right}':eval=frame[panrv{tag}];[panlv{tag}][panrv{tag}]amerge=inputs=2,aformat=channel_layouts=stereo{rest}"
    )
}

/// Offline mixdown of the project's full audio: every audible track's
/// clips with per-clip volume/pan/keyframe automation, track volume,
/// ducking attenuation and master automation, summed sample-accurately
/// at the project rate. This one routine serves both export audio and
/// playback preview rendering — the mix cannot diverge between what the
/// editor hears and what the file contains because there is only one
/// implementation of it.
pub fn render_audio_mix(
    project: &Project,
    cache_dir: impl AsRef<Path>,
) -> Result<PathBuf, AudioRenderError> {
    let cache_dir = cache_dir.as_ref();
    fs::create_dir_all(cache_dir).map_err(AudioRenderError::CacheDirectory)?;
    let output = audio_cache_path(project, cache_dir);
    if output.exists() {
        return Ok(output);
    }

    let duration = project.duration().max(0.01);
    let clips = audible_clips(project);
    let mut args = vec![
        "-hide_banner".into(),
        "-y".into(),
        "-f".into(),
        "lavfi".into(),
        "-t".into(),
        format_time(duration),
        "-i".into(),
        "anullsrc=r=48000:cl=stereo".into(),
    ];
    let mut audible_inputs = Vec::new();
    for (clip, ducking) in clips {
        if !matches!(clip.asset.media_type, AssetType::Audio | AssetType::Video) {
            continue;
        }
        let Ok(info) = probe_media(&clip.asset.path) else {
            continue;
        };
        if info.audio_codec.is_none() {
            continue;
        }
        args.extend([
            "-ss".into(),
            format_time(clip.source_in),
            "-t".into(),
            format_time(clip.source_duration()),
            "-i".into(),
            clip.asset.path.clone(),
        ]);
        audible_inputs.push((clip, ducking));
    }

    if audible_inputs.is_empty() {
        args.extend([
            "-map".into(),
            "0:a".into(),
            "-t".into(),
            format_time(duration),
            "-c:a".into(),
            "pcm_s16le".into(),
            "-ar".into(),
            "48000".into(),
            "-ac".into(),
            "2".into(),
            output.to_string_lossy().into_owned(),
        ]);
    } else {
        let mut parts = Vec::new();
        let mut input_labels = vec!["[0:a]".to_string()];
        for (index, (clip, ducking)) in audible_inputs.iter().enumerate() {
            let input_index = index + 1;
            let label = format!("a{index}");
            let delay_ms = (clip.timeline_start * 1000.0).round().max(0.0) as u64;
            let chain = clip_audio_filter_chain(clip);
            parts.push(format!(
                "[{input_index}:a]{chain},adelay={delay_ms}|{delay_ms}[{label}]"
            ));
            input_labels.push(format!("{label}|{}", format_number(*ducking)));
        }
        let master = master_volume_filter(project)
            .map(|filter| format!(",{filter}"))
            .unwrap_or_default();
        let mut final_labels = vec!["[0:a]".to_string()];
        let mut normal_labels = Vec::new();
        let mut ducked_labels = Vec::new();
        let mut ducking_amount = 0.0_f64;
        for entry in input_labels.iter().skip(1) {
            let (label, amount) = entry.split_once('|').unwrap();
            let amount = amount.parse::<f64>().unwrap_or_default();
            if amount > 0.000_001 {
                ducked_labels.push(format!("[{label}]"));
                ducking_amount = ducking_amount.max(amount);
            } else {
                normal_labels.push(format!("[{label}]"));
            }
        }
        if !ducked_labels.is_empty() && !normal_labels.is_empty() {
            parts.push(format!(
                "{}amix=inputs={}:duration=longest:dropout_transition=0[npre]",
                normal_labels.concat(),
                normal_labels.len()
            ));
            parts.push(format!(
                "{}amix=inputs={}:duration=longest:dropout_transition=0[dpre]",
                ducked_labels.concat(),
                ducked_labels.len()
            ));
            parts.push("[npre]asplit=2[nfinal][duckside]".into());
            let ratio = 2.0 + ducking_amount * 18.0;
            let threshold = 0.08 - ducking_amount * 0.055;
            // normalize the sidechain key hard: amix scaling and clip volumes
            // attenuate it unpredictably, and compression depth collapses when
            // the key barely clears the threshold — gain + limiter makes the
            // key sit well above threshold whenever the program material plays
            parts.push(format!(
                "[duckside]volume=8,alimiter=limit=0.9,aformat=sample_rates=48000:channel_layouts=stereo[duckkey];[dpre]aformat=sample_rates=48000:channel_layouts=stereo[dprest];[dprest][duckkey]sidechaincompress=threshold={}:ratio={}:attack=20:release=450:makeup=1[ducked]",
                format_number(threshold.max(0.005)),
                format_number(ratio)
            ));
            final_labels.push("[nfinal]".into());
            final_labels.push("[ducked]".into());
        } else {
            final_labels.extend(normal_labels);
            final_labels.extend(ducked_labels);
        }
        parts.push(format!(
            "{}amix=inputs={}:duration=longest:dropout_transition=0,alimiter=limit=0.95,atrim=0:{},asetpts=PTS-STARTPTS{}[outa]",
            final_labels.concat(),
            final_labels.len(),
            format_time(duration),
            master
        ));
        args.extend([
            "-filter_complex".into(),
            parts.join(";"),
            "-map".into(),
            "[outa]".into(),
            "-t".into(),
            format_time(duration),
            "-c:a".into(),
            "pcm_s16le".into(),
            "-ar".into(),
            "48000".into(),
            "-ac".into(),
            "2".into(),
            output.to_string_lossy().into_owned(),
        ]);
    }

    let result = Command::new("ffmpeg")
        .args(&args)
        .output()
        .map_err(AudioRenderError::Spawn)?;
    if !result.status.success() {
        return Err(AudioRenderError::Ffmpeg(
            String::from_utf8_lossy(&result.stderr).trim().to_string(),
        ));
    }
    Ok(output)
}

fn audible_clips(project: &Project) -> Vec<(Clip, f64)> {
    let mut clips = Vec::new();
    let solo_active = project.tracks.iter().any(|track| track.solo);
    for track in &project.tracks {
        if track.muted
            || (solo_active && !track.solo)
            || matches!(track.kind, TrackKind::Text | TrackKind::Adjustment)
        {
            continue;
        }
        clips.extend(track.ordered_clips().into_iter().map(|clip| {
            let ducking = track.ducking.clamp(0.0, 1.0);
            let mut clip = clip.clone();
            if let Some(automation) = track.volume_keyframes.iter().find(|keyframes| {
                keyframes.property == "track.volume" && !keyframes.points.is_empty()
            }) {
                clip.keyframes.push(automation.clone());
            } else {
                clip.volume *= track.volume;
            }
            (clip, ducking)
        }));
    }
    clips.sort_by(|a, b| {
        a.0.timeline_start
            .partial_cmp(&b.0.timeline_start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    clips
}

pub fn export_audio_mix(
    project: &Project,
    output: impl AsRef<Path>,
    audio_codec: &str,
    audio_bitrate: &str,
) -> Result<PathBuf, AudioRenderError> {
    export_audio_mix_with_options(project, output, audio_codec, audio_bitrate, false)
}

pub fn export_audio_mix_with_options(
    project: &Project,
    output: impl AsRef<Path>,
    audio_codec: &str,
    audio_bitrate: &str,
    normalize_audio: bool,
) -> Result<PathBuf, AudioRenderError> {
    let output = output.as_ref().to_path_buf();
    let cache_dir = output
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(".rustcut-audio-cache");
    let mix = render_audio_mix(project, &cache_dir)?;
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).map_err(AudioRenderError::CacheDirectory)?;
    }
    let codec_args: Vec<String> = if output
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("wav"))
    {
        vec!["-c:a".into(), "pcm_s16le".into()]
    } else {
        vec![
            "-c:a".into(),
            audio_codec.to_owned(),
            "-b:a".into(),
            audio_bitrate.to_owned(),
        ]
    };
    let mut args = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-i".into(),
        mix.to_string_lossy().into_owned(),
    ];
    if normalize_audio {
        args.extend(["-af".into(), "loudnorm=I=-16:TP=-1.5:LRA=11".into()]);
    }
    args.extend(codec_args);
    args.push(output.to_string_lossy().into_owned());
    let result = Command::new("ffmpeg")
        .args(&args)
        .output()
        .map_err(AudioRenderError::Spawn)?;
    if result.status.success() {
        Ok(output)
    } else {
        Err(AudioRenderError::Ffmpeg(
            String::from_utf8_lossy(&result.stderr).trim().to_owned(),
        ))
    }
}

fn number_param(params: &serde_json::Value, key: &str, default: f64) -> f64 {
    params
        .get(key)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(default)
}

fn format_time(value: f64) -> String {
    format!("{value:.6}")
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
